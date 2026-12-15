//! Discord, through a channel's webhook: Moli's notifications land in a
//! channel of the household's server, and the Discord app on each phone
//! shows them. No bot, no gateway, no way in: one HTTPS call out to
//! `discord.com`.
//!
//! One device, « Discord », whose `push` point sends its text, like a phone
//! paired through the Moli app: the « Téléphone » channel of automations and
//! the assistant's reminders reach it with nothing changed elsewhere. A
//! command like any other: journaled, guarded.
//!
//! - **Secret** `webhook` (the webhook's address,
//!   `https://discord.com/api/webhooks/<id>/<token>`), in the vault: never in
//!   `moli.toml`, never in a log or an error.
//! - **At start**: the webhook is read (`GET`); a refusal (deleted, wrong
//!   token) stops the driver until a human fixes it.
//! - **A cap per instance** (a few messages a minute, a few dozen an hour):
//!   a runaway automation cannot flood the channel. What goes beyond is
//!   refused and journaled.
//! - **A refusal stops the sending** (the webhook deleted): until a human
//!   sets a new one and restarts. Discord's own rate limit (429) refuses the
//!   message without stopping.
//! - **Text stays text**: no mention reaches anyone (`allowed_mentions`
//!   empty), the title and the message cut to Discord's limits.

mod api;

use std::collections::VecDeque;
use std::time::Duration;

use api::{Client, Failure, Message};
use moli_core::{Access, Device, DeviceId, Kind, PointSpec, Semantic, Value};
use moli_runtime::{BoxFuture, Driver, DriverCtx};
use serde::Deserialize;
use tokio::time::Instant;

const WEBHOOK: &str = "webhook";
/// Discord's limits (characters) for an embed's title and description.
const MAX_TITLE: usize = 256;
const MAX_BODY: usize = 4000;
const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The name the messages are signed with; the webhook's own when absent.
    #[serde(default)]
    pub username: Option<String>,
    /// Messages at most in a minute.
    #[serde(default = "default_per_minute")]
    pub per_minute: u32,
    /// Messages at most in an hour.
    #[serde(default = "default_per_hour")]
    pub per_hour: u32,
}

const fn default_per_minute() -> u32 {
    5
}

const fn default_per_hour() -> u32 {
    30
}

#[derive(Debug)]
pub struct Discord {
    config: Config,
}

impl Discord {
    pub fn new(config: Config) -> anyhow::Result<Self> {
        anyhow::ensure!(
            config
                .username
                .as_deref()
                .is_none_or(|u| (1..=80).contains(&u.chars().count())),
            "username: 1 to 80 characters"
        );
        anyhow::ensure!(
            (1..=30).contains(&config.per_minute),
            "per_minute: from 1 to 30"
        );
        anyhow::ensure!(
            (config.per_minute..=600).contains(&config.per_hour),
            "per_hour: from per_minute to 600"
        );
        Ok(Self { config })
    }
}

impl Driver for Discord {
    fn kind(&self) -> &'static str {
        "discord"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(&self.config, ctx))
    }
}

/// « Title\nMessage », or just a message (titled « Moli »), cut to Discord's
/// limits rather than refused.
fn message(text: &str) -> Option<Message> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (title, body) = match text.split_once('\n') {
        Some((t, b)) if !t.trim().is_empty() && !b.trim().is_empty() => (t.trim(), b.trim()),
        _ => ("Moli", text),
    };
    Some(Message {
        title: cut(title, MAX_TITLE),
        body: cut(body, MAX_BODY),
    })
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

/// The messages that left in the last hour, to keep to the instance's cap.
#[derive(Debug)]
struct Cap {
    per_minute: usize,
    per_hour: usize,
    sent: VecDeque<Instant>,
}

impl Cap {
    fn new(config: &Config) -> Self {
        Self {
            per_minute: config.per_minute as usize,
            per_hour: config.per_hour as usize,
            sent: VecDeque::new(),
        }
    }

    /// One more message may leave now (and is counted).
    fn take(&mut self, now: Instant) -> bool {
        while self
            .sent
            .front()
            .is_some_and(|t| now.duration_since(*t) >= HOUR)
        {
            self.sent.pop_front();
        }
        let last_minute = self
            .sent
            .iter()
            .filter(|t| now.duration_since(**t) < MINUTE)
            .count();
        if last_minute >= self.per_minute || self.sent.len() >= self.per_hour {
            return false;
        }
        self.sent.push_back(now);
        true
    }
}

/// The instance's sending: the webhook, the cap, and why it stopped.
struct Sender<'a> {
    client: Client<'a>,
    username: Option<String>,
    cap: Cap,
    stopped: Option<String>,
}

impl Sender<'_> {
    /// `push`: one message, unless stopped or over the cap. `Err` holds what
    /// the household reads; `stop` is set when Discord refused the webhook.
    async fn push(&mut self, text: &str, now: Instant) -> Result<(), String> {
        if let Some(why) = &self.stopped {
            return Err(moli_i18n::tr!("pilotes.discord.arrete", why = why));
        }
        let Some(message) = message(text) else {
            return Err(moli_i18n::tr!("pilotes.discord.message_vide"));
        };
        if !self.cap.take(now) {
            tracing::warn!(
                per_minute = self.cap.per_minute,
                per_hour = self.cap.per_hour,
                "discord: over the cap, message refused"
            );
            return Err(moli_i18n::tr!(
                "pilotes.discord.trop_de_messages",
                per_minute = self.cap.per_minute,
                per_hour = self.cap.per_hour
            ));
        }
        match self.client.send(&message, self.username.as_deref()).await {
            Ok(()) => Ok(()),
            Err(failure) => {
                let text = failure.text();
                if matches!(failure, Failure::Refused { .. }) {
                    self.stopped = Some(text.clone());
                }
                Err(text)
            }
        }
    }
}

fn describe(ctx: &DriverCtx, id: &DeviceId) -> Device {
    Device {
        id: id.clone(),
        instance: ctx.instance().clone(),
        native_name: "Discord".into(),
        manufacturer: Some("Discord".into()),
        model: Some(moli_i18n::tr!("pilotes.discord.modele").into()),
        description: Some(moli_i18n::tr!("pilotes.discord.description").into()),
        native_room: None,
        members: Vec::new(),
        points: vec![PointSpec {
            key: "push".into(),
            label: moli_i18n::tr!("pilotes.discord.envoyer").into(),
            kind: Kind::Text,
            access: Access {
                read: false,
                write: true,
            },
            unit: None,
            semantic: Semantic::Other,
        }],
    }
}

async fn park(ctx: &DriverCtx, id: &DeviceId, reason: String) -> anyhow::Result<()> {
    ctx.set_availability(id, false);
    ctx.wait_for(reason);
    ctx.cancelled().await;
    Ok(())
}

async fn run(config: &Config, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    let id = ctx.device_id("discord");
    ctx.upsert_device(describe(ctx, &id));
    let Some(webhook) = ctx.secret(WEBHOOK) else {
        return park(ctx, &id, moli_i18n::tr!("pilotes.discord.webhook_manquant")).await;
    };
    let Some(path) = api::webhook_path(webhook.trim()) else {
        return park(ctx, &id, moli_i18n::tr!("pilotes.discord.webhook_invalide")).await;
    };
    let web: &dyn api::Web = &api::Internet;
    let client = Client::new(web, path);
    match client.check().await {
        Ok(()) => {}
        // A refused webhook will not get better by asking every minute.
        Err(failure @ Failure::Refused { .. }) => {
            let why = failure.text();
            let reason = moli_i18n::tr!("pilotes.discord.webhook_refuse", why = why);
            return park(ctx, &id, reason).await;
        }
        Err(failure) => anyhow::bail!(failure.text()),
    }
    ctx.set_availability(&id, true);
    ctx.ready();
    tracing::info!(instance = %ctx.instance(), "discord ready");

    let mut sender = Sender {
        client,
        username: config.username.clone(),
        cap: Cap::new(config),
        stopped: None,
    };
    while let Some(command) = ctx.next_command().await {
        let result = match (&*command.key, &command.value) {
            ("push", Value::Text(text)) => {
                let result = sender.push(text, Instant::now()).await;
                if let Some(why) = &sender.stopped {
                    tracing::warn!(instance = %ctx.instance(), "discord: sending stopped");
                    ctx.set_availability(&id, false);
                    ctx.wait_for(why.clone());
                }
                result
            }
            ("push", _) => Err(moli_i18n::tr!("pilotes.discord.message_texte")),
            _ => Err(moli_i18n::tr!(
                "pilotes.discord.ne_s_ecrit_pas",
                point = command.key
            )),
        };
        command.reply(result);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::fake::{Fake, Reply};

    fn config() -> Config {
        Config {
            username: None,
            per_minute: 2,
            per_hour: 3,
        }
    }

    #[test]
    fn a_text_makes_a_titled_message_cut_to_the_limits() {
        let m = message("Lessive\nLe linge est prêt").unwrap();
        assert_eq!(
            (m.title.as_str(), m.body.as_str()),
            ("Lessive", "Le linge est prêt")
        );
        let m = message("Une ligne").unwrap();
        assert_eq!((m.title.as_str(), m.body.as_str()), ("Moli", "Une ligne"));
        assert!(message("  \n ").is_none());
        let long = message(&"a".repeat(MAX_BODY + 10)).unwrap();
        assert_eq!(long.body.chars().count(), MAX_BODY);
        assert!(long.body.ends_with('…'));
    }

    #[test]
    fn the_cap_counts_the_minute_and_the_hour() {
        let mut cap = Cap::new(&config());
        let t = Instant::now();
        assert!(cap.take(t));
        assert!(cap.take(t));
        assert!(!cap.take(t), "two a minute");
        assert!(cap.take(t + MINUTE));
        assert!(!cap.take(t + MINUTE * 2), "three an hour");
        assert!(cap.take(t + HOUR + MINUTE));
    }

    #[test]
    fn only_a_discord_webhook_address_is_taken() {
        assert_eq!(
            api::webhook_path("https://discord.com/api/webhooks/123/abc-DEF_9").as_deref(),
            Some("/api/webhooks/123/abc-DEF_9")
        );
        assert!(api::webhook_path("https://discordapp.com/api/webhooks/123/abc").is_some());
        assert!(api::webhook_path("http://discord.com/api/webhooks/123/abc").is_none());
        assert!(api::webhook_path("https://evil.example/api/webhooks/123/abc").is_none());
        assert!(api::webhook_path("https://discord.com/api/webhooks/12x/abc").is_none());
        assert!(api::webhook_path("https://discord.com/api/webhooks/123/a/b").is_none());
    }

    #[tokio::test]
    async fn a_message_leaves_as_an_embed_without_mentions() {
        let web = Fake::new(vec![Reply::Status(204)]);
        let mut sender = Sender {
            client: Client::new(&web, "/api/webhooks/1/t".into()),
            username: Some("Maison".into()),
            cap: Cap::new(&config()),
            stopped: None,
        };
        assert_eq!(
            sender.push("Lessive\nFini @everyone", Instant::now()).await,
            Ok(())
        );
        let asked = web.asked();
        assert_eq!(asked[0].method, "POST");
        assert_eq!(asked[0].path, "/api/webhooks/1/t");
        let body: serde_json::Value = serde_json::from_str(&asked[0].body).unwrap();
        assert_eq!(body["embeds"][0]["title"], "Lessive");
        assert_eq!(body["embeds"][0]["description"], "Fini @everyone");
        assert_eq!(body["username"], "Maison");
        assert_eq!(body["allowed_mentions"]["parse"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn a_refused_webhook_stops_the_sending_a_rate_limit_does_not() {
        let web = Fake::new(vec![Reply::Status(429), Reply::Status(404)]);
        let mut sender = Sender {
            client: Client::new(&web, "/api/webhooks/1/t".into()),
            username: None,
            cap: Cap::new(&Config {
                per_minute: 10,
                per_hour: 10,
                ..config()
            }),
            stopped: None,
        };
        assert!(sender.push("a", Instant::now()).await.is_err());
        assert!(sender.stopped.is_none(), "429 only refuses that message");
        assert!(sender.push("b", Instant::now()).await.is_err());
        assert!(sender.stopped.is_some(), "404: the webhook is gone");
        assert!(sender.push("c", Instant::now()).await.is_err());
        assert_eq!(web.asked().len(), 2, "nothing more leaves once stopped");
    }
}
