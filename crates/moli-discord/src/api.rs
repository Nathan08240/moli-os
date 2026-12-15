//! The webhook API of Discord, as little of it as Moli needs: read the
//! webhook (is it still there?), post a message. JSON to `discord.com`, the
//! answers bounded. The webhook's token is in its path: never in an error,
//! never in a log.

use std::time::Duration;

use bytes::Bytes;
use http::header::{CONTENT_TYPE, HeaderMap, USER_AGENT};
use http::{Method, Request, StatusCode};
use http_body_util::Full;
use moli_runtime::BoxFuture;

pub(crate) const HOST: &str = "discord.com";
const LIMIT: Duration = Duration::from_secs(15);
const MAX_BODY: usize = 64 * 1024;
const AGENT: &str = "MoliOS (https://github.com/rudy-io/moli-os, 1)";

/// One HTTPS exchange with Discord: the network, or a test's fake.
pub(crate) trait Web: Send + Sync {
    fn send(
        &self,
        request: Request<Full<Bytes>>,
    ) -> BoxFuture<'_, anyhow::Result<(StatusCode, HeaderMap, Bytes)>>;
}

/// The real network, checked against the public CAs.
#[derive(Debug)]
pub(crate) struct Internet;

impl Web for Internet {
    fn send(
        &self,
        request: Request<Full<Bytes>>,
    ) -> BoxFuture<'_, anyhow::Result<(StatusCode, HeaderMap, Bytes)>> {
        Box::pin(moli_net::web_with_headers(
            HOST, 443, true, request, LIMIT, MAX_BODY,
        ))
    }
}

/// Why Discord took nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// Discord cannot be reached (the cause, from the network only).
    Network(String),
    /// Discord refuses the webhook (4xx other than 429): deleted, or a wrong
    /// token. Insisting is pointless.
    Refused { status: u16 },
    /// Too many messages for Discord right now (429): this one is dropped.
    Busy,
    /// Discord's own trouble (5xx).
    Server { status: u16 },
}

impl Failure {
    /// The line a person reads (journal, command reply).
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Network(cause) => moli_i18n::tr!("pilotes.discord.injoignable", cause = cause),
            Self::Refused { status } => moli_i18n::tr!("pilotes.discord.refuse", status = status),
            Self::Busy => moli_i18n::tr!("pilotes.discord.occupe"),
            Self::Server { status } => {
                moli_i18n::tr!("pilotes.discord.erreur_serveur", status = status)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Message {
    pub title: String,
    pub body: String,
}

/// The path of a Discord webhook's address
/// (`https://discord.com/api/webhooks/<id>/<token>`), or `None` for any
/// other address: the token never leaves for another host.
pub(crate) fn webhook_path(address: &str) -> Option<String> {
    let rest = address
        .strip_prefix("https://discord.com")
        .or_else(|| address.strip_prefix("https://discordapp.com"))
        .or_else(|| address.strip_prefix("https://canary.discord.com"))
        .or_else(|| address.strip_prefix("https://ptb.discord.com"))?;
    let tail = rest.strip_prefix("/api/webhooks/")?;
    let (id, token) = tail.split_once('/')?;
    let token_ok = !token.is_empty()
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && token_ok)
        .then(|| format!("/api/webhooks/{id}/{token}"))
}

pub(crate) struct Client<'a> {
    web: &'a dyn Web,
    /// `/api/webhooks/<id>/<token>`: a secret.
    path: String,
}

impl std::fmt::Debug for Client<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}

impl<'a> Client<'a> {
    pub(crate) fn new(web: &'a dyn Web, path: String) -> Self {
        Self { web, path }
    }

    /// The webhook is still there and the token is right.
    pub(crate) async fn check(&self) -> Result<(), Failure> {
        self.exchange(request(Method::GET, &self.path, None)).await
    }

    /// One message, as an embed (a title, a text); nobody mentioned.
    pub(crate) async fn send(
        &self,
        message: &Message,
        username: Option<&str>,
    ) -> Result<(), Failure> {
        let mut body = serde_json::json!({
            "embeds": [{ "title": message.title, "description": message.body, "color": 0x00f5_a623 }],
            "allowed_mentions": { "parse": [] },
        });
        if let Some(name) = username {
            body["username"] = name.into();
        }
        self.exchange(request(Method::POST, &self.path, Some(body.to_string())))
            .await
    }

    async fn exchange(&self, request: Request<Full<Bytes>>) -> Result<(), Failure> {
        let (status, _, _) = self
            .web
            .send(request)
            .await
            .map_err(|e| Failure::Network(e.root_cause().to_string()))?;
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(Failure::Busy);
        }
        if status.is_client_error() {
            return Err(Failure::Refused {
                status: status.as_u16(),
            });
        }
        if !status.is_success() {
            return Err(Failure::Server {
                status: status.as_u16(),
            });
        }
        Ok(())
    }
}

fn request(method: Method, path: &str, json: Option<String>) -> Request<Full<Bytes>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(USER_AGENT, AGENT);
    if json.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    builder
        .body(Full::new(Bytes::from(json.unwrap_or_default())))
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod fake {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;

    /// What a test saw leave.
    #[derive(Clone, Debug)]
    pub struct Asked {
        pub method: String,
        pub path: String,
        pub body: String,
    }

    /// One scripted answer.
    pub enum Reply {
        Status(u16),
    }

    /// A scripted Discord: answers in order, whatever was asked.
    pub struct Fake {
        script: Mutex<VecDeque<Reply>>,
        asked: Mutex<Vec<Asked>>,
    }

    impl Fake {
        pub fn new(script: Vec<Reply>) -> Self {
            Self {
                script: Mutex::new(script.into()),
                asked: Mutex::new(Vec::new()),
            }
        }

        pub fn asked(&self) -> Vec<Asked> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl Web for Fake {
        fn send(
            &self,
            request: Request<Full<Bytes>>,
        ) -> BoxFuture<'_, anyhow::Result<(StatusCode, HeaderMap, Bytes)>> {
            Box::pin(async move {
                use http_body_util::BodyExt as _;
                let (head, body) = request.into_parts();
                let body = body.collect().await?.to_bytes();
                self.asked.lock().unwrap().push(Asked {
                    method: head.method.to_string(),
                    path: head.uri.to_string(),
                    body: String::from_utf8_lossy(&body).into_owned(),
                });
                let Some(Reply::Status(status)) = self.script.lock().unwrap().pop_front() else {
                    anyhow::bail!("nothing scripted");
                };
                Ok((
                    StatusCode::from_u16(status)?,
                    HeaderMap::new(),
                    Bytes::new(),
                ))
            })
        }
    }
}
