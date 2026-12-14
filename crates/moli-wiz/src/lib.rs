//! WiZ lights and plugs, 100 % local, through the API they answer on UDP
//! port 38899: power, dimming, white temperature and colour, by what each
//! model can do. No cloud, no account, no key.
//!
//! One instance runs every light it finds: by a `getPilot` sent to the
//! broadcast address unless `discovery = false`, and at the addresses of
//! `hosts`. A light is known by its MAC address (in every reading), never by
//! its IP address. Its module name (`getSystemConfig`) says what it can do;
//! a light is published once it has said it. An order is acknowledged by the
//! light, then its state is read back: what is published is what it did.
//!
//! Split in two: `wire` (the messages, no socket) and the loop below.

mod wire;

use std::collections::{BTreeMap, BTreeSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use anyhow::{Context as _, bail};
use moli_core::{Access, Device, DeviceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_runtime::{BoxFuture, Driver, DriverCtx};
use serde::Deserialize;
use tokio::net::UdpSocket;
use tokio::time::Instant;

use wire::{Family, Order, Pilot, Reply, Rgb};

/// Polls without an answer before a light is shown offline: one datagram
/// lost is not a light gone (a light switched off at the wall is).
const MISSES: u32 = 3;
/// A new search while a light is missing or offline, or none is known…
const SEARCH_MISSING: Duration = Duration::from_secs(60);
/// …and otherwise, for new lights and new addresses.
const SEARCH_AGAIN: Duration = Duration::from_secs(300);
/// How long the first search listens.
const FIRST_SEARCH: Duration = Duration::from_secs(2);
/// Lights one instance runs at most.
const MAX_LIGHTS: usize = 100;
/// How long an order's acknowledgement is waited for (sent twice at most),
/// then the reading after it: 2.7 s in all, within the hub's 5 s.
const ACK: Duration = Duration::from_millis(1000);
const READ: Duration = Duration::from_millis(700);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Addresses asked directly (lights with a fixed address, or on a
    /// network the broadcast does not reach).
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Also look for lights with a broadcast on the local network.
    #[serde(default = "yes")]
    pub discovery: bool,
    /// Where the search is broadcast (a directed broadcast such as
    /// `192.168.1.255` when the limited one does not leave the machine).
    #[serde(default = "default_broadcast")]
    pub broadcast: String,
    /// Seconds between two readings of each light.
    #[serde(default = "default_poll")]
    pub poll_secs: u64,
}

fn yes() -> bool {
    true
}

fn default_broadcast() -> String {
    "255.255.255.255".into()
}

fn default_poll() -> u64 {
    5
}

#[derive(Debug)]
pub struct Wiz {
    hosts: Vec<Ipv4Addr>,
    broadcast: Option<Ipv4Addr>,
    poll: Duration,
}

impl Wiz {
    /// # Errors
    /// An address that is not IPv4, nothing to look for, or a poll period
    /// out of bounds.
    pub fn new(config: Config) -> anyhow::Result<Self> {
        let Config {
            hosts,
            discovery,
            broadcast,
            poll_secs,
        } = config;
        let address = |h: &str| {
            h.trim()
                .parse::<Ipv4Addr>()
                .with_context(|| moli_i18n::tr!("pilotes.wiz.adresse_invalide", host = h))
        };
        let hosts = hosts
            .iter()
            .map(|h| address(h))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let broadcast = if discovery {
            Some(address(&broadcast)?)
        } else {
            None
        };
        if hosts.is_empty() && broadcast.is_none() {
            bail!(moli_i18n::tr!("pilotes.wiz.rien_a_chercher"));
        }
        if !(1..=3600).contains(&poll_secs) {
            bail!(moli_i18n::tr!("pilotes.wiz.poll_secs"));
        }
        Ok(Self {
            hosts,
            broadcast,
            poll: Duration::from_secs(poll_secs),
        })
    }
}

impl Driver for Wiz {
    fn kind(&self) -> &'static str {
        "wiz"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(self, ctx))
    }
}

/// One light, as the driver knows it.
#[derive(Debug)]
struct Light {
    /// Its MAC address, lower case: its identity.
    native: String,
    at: Ipv4Addr,
    /// Its module name and what it can do, once it has said them.
    module: Option<(String, Family)>,
    kelvin: (u16, u16),
    /// Polls sent since its last answer.
    misses: u32,
    online: bool,
    /// Its last reading, published as soon as the light is.
    pilot: Option<Pilot>,
}

impl Light {
    fn family(&self) -> Option<Family> {
        self.module.as_ref().map(|(_, family)| *family)
    }
}

/// The order a command asks, if this light takes it.
fn order(key: &str, value: &Value, family: Family, kelvin: (u16, u16)) -> Result<Order, String> {
    let refuse = || moli_i18n::tr!("pilotes.wiz.ne_se_regle_pas", point = key);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let within = |min: u16, max: u16| {
        value
            .as_f64()
            .filter(|n| n.is_finite())
            .map(|n| n.round().clamp(f64::from(min), f64::from(max)) as u16)
            .ok_or_else(refuse)
    };
    match key {
        "on" => match *value {
            Value::Bool(on) => Ok(Order::Turn(on)),
            _ => Err(refuse()),
        },
        "brightness" if family.dims() => {
            let (min, max) = wire::DIMMING;
            let percent = within(min.into(), max.into())?;
            Ok(Order::Dimming(u8::try_from(percent).unwrap_or(max)))
        }
        "color_temp" if family.whites() => Ok(Order::Kelvin(within(kelvin.0, kelvin.1)?)),
        "color" if family.colours() => {
            let text = match value {
                Value::Text(text) => Some(&**text),
                _ => None,
            };
            text.and_then(Rgb::parse)
                .map(Order::Color)
                .ok_or_else(|| moli_i18n::tr!("pilotes.wiz.couleur_invalide"))
        }
        _ => Err(refuse()),
    }
}

/// A reading as the values of the points this light has. A field the light
/// left out is not published: a white stays while it shows a colour.
fn values(pilot: &Pilot, family: Family) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    if let Some(on) = pilot.on {
        out.push(("on", Value::Bool(on)));
    }
    if let Some(percent) = pilot.dimming.filter(|_| family.dims()) {
        out.push(("brightness", Value::Int(i64::from(percent))));
    }
    if let Some(kelvin) = pilot.kelvin.filter(|_| family.whites()) {
        out.push(("color_temp", Value::Int(i64::from(kelvin))));
    }
    if let Some(color) = pilot.color.filter(|_| family.colours()) {
        out.push(("color", Value::from(color.hex().as_str())));
    }
    out
}

/// The points of a light, under the keys and meanings of the other light
/// drivers, by what its family can do.
fn points(family: Family, kelvin: (u16, u16)) -> Vec<PointSpec> {
    let spec =
        |key: &str, label: String, kind: Kind, unit: Option<Unit>, semantic: Semantic| PointSpec {
            key: key.into(),
            label: label.into(),
            kind,
            access: Access {
                read: true,
                write: true,
            },
            unit,
            semantic,
        };
    let range = |min: f64, max: f64| Kind::Numeric {
        min: Some(min),
        max: Some(max),
        step: Some(1.0),
    };
    let mut points = vec![spec(
        "on",
        moli_i18n::tr!("pilotes.wiz.allumee"),
        Kind::Binary,
        None,
        Semantic::OnOff,
    )];
    if family.dims() {
        points.push(spec(
            "brightness",
            moli_i18n::tr!("pilotes.wiz.luminosite"),
            range(wire::DIMMING.0.into(), wire::DIMMING.1.into()),
            Some(Unit::Percent),
            Semantic::Brightness,
        ));
    }
    if family.whites() {
        points.push(spec(
            "color_temp",
            moli_i18n::tr!("pilotes.wiz.temperature_couleur"),
            range(kelvin.0.into(), kelvin.1.into()),
            Unit::parse("K"),
            Semantic::ColorTemp,
        ));
    }
    if family.colours() {
        points.push(spec(
            "color",
            moli_i18n::tr!("pilotes.wiz.couleur"),
            Kind::Text,
            None,
            Semantic::Color,
        ));
    }
    points
}

/// The local API gives a light no name: what it is and the end of its MAC
/// address tell two lights apart.
fn device(ctx: &DriverCtx, light: &Light) -> Option<Device> {
    let (module, family) = light.module.as_ref()?;
    let end = &light.native[light.native.len().saturating_sub(4)..];
    let name = if *family == Family::Socket {
        moli_i18n::tr!("pilotes.wiz.prise", end = end)
    } else {
        moli_i18n::tr!("pilotes.wiz.lumiere", end = end)
    };
    Some(Device {
        id: ctx.device_id(&light.native),
        instance: ctx.instance().clone(),
        native_name: name.into(),
        manufacturer: Some("WiZ".into()),
        model: Some(module.as_str().into()),
        description: None,
        native_room: None,
        members: Vec::new(),
        points: points(*family, light.kelvin),
    })
}

/// The socket and the lights it serves.
struct Session<'a> {
    wiz: &'a Wiz,
    socket: UdpSocket,
    lights: BTreeMap<String, Light>,
}

impl Session<'_> {
    async fn send(&self, to: Ipv4Addr, message: &[u8]) {
        if let Err(error) = self.socket.send_to(message, (to, wire::PORT)).await {
            tracing::debug!(%to, %error, "wiz datagram not sent");
        }
    }

    /// Asks who is there: the broadcast address, and each one of `hosts`.
    async fn search(&self) {
        let ask = wire::get_pilot();
        if let Some(broadcast) = self.wiz.broadcast {
            self.send(broadcast, &ask).await;
        }
        for host in &self.wiz.hosts {
            self.send(*host, &ask).await;
        }
    }

    /// A light at `at`, by its address (the answers without a MAC).
    fn at(&mut self, at: Ipv4Addr) -> Option<&mut Light> {
        self.lights.values_mut().find(|l| l.at == at)
    }

    /// Publishes a light and its last reading, once it said what it is.
    fn publish(ctx: &DriverCtx, light: &Light) {
        let Some(device) = device(ctx, light) else {
            return;
        };
        let id = device.id.clone();
        ctx.upsert_device(device);
        ctx.set_availability(&id, light.online);
        if let (Some(pilot), Some(family)) = (light.pilot, light.family()) {
            for (key, value) in values(&pilot, family) {
                ctx.set_state(&id, key, value);
            }
        }
    }

    /// One datagram heard: what it says, and who said it, for an order
    /// waiting on that light.
    async fn datagram(
        &mut self,
        ctx: &DriverCtx,
        bytes: &[u8],
        from: SocketAddr,
    ) -> Option<(Ipv4Addr, Reply)> {
        let SocketAddr::V4(from) = from else {
            return None;
        };
        let from = *from.ip();
        let reply = wire::decode(bytes)?;
        match &reply {
            Reply::Pilot { mac, pilot } => {
                let full = self.lights.len() >= MAX_LIGHTS;
                if !self.lights.contains_key(mac) {
                    if full {
                        ctx.warn(moli_i18n::tr!("pilotes.wiz.trop", max = MAX_LIGHTS));
                        return None;
                    }
                    tracing::info!(instance = %ctx.instance(), light = %mac, "wiz light met");
                    // Another light kept this address: it moved, or is gone.
                    if let Some(other) = self.at(from) {
                        other.at = Ipv4Addr::UNSPECIFIED;
                    }
                    self.lights.insert(
                        mac.clone(),
                        Light {
                            native: mac.clone(),
                            at: from,
                            module: None,
                            kelvin: wire::KELVIN,
                            misses: 0,
                            online: true,
                            pilot: None,
                        },
                    );
                }
                let light = self.lights.get_mut(mac)?;
                if light.at != from {
                    tracing::info!(instance = %ctx.instance(), light = %mac, new = %from, "wiz found at a new address");
                    light.at = from;
                }
                light.misses = 0;
                let back = !light.online;
                light.online = true;
                light.pilot = Some(*pilot);
                match light.family() {
                    None => {
                        self.send(from, &wire::get_system_config()).await;
                    }
                    Some(family) => {
                        let id = ctx.device_id(mac);
                        if back {
                            ctx.set_availability(&id, true);
                        }
                        for (key, value) in values(pilot, family) {
                            ctx.set_state(&id, key, value);
                        }
                    }
                }
            }
            Reply::System { mac, module } => {
                let light = self.lights.get_mut(mac)?;
                if light.module.is_none() {
                    let family = Family::of(module);
                    light.module = Some((module.clone(), family));
                    Self::publish(ctx, light);
                    if family.whites() {
                        self.send(from, &wire::get_model_config()).await;
                    }
                }
            }
            Reply::Range { kelvin } => {
                let light = self.at(from)?;
                if light.kelvin != *kelvin {
                    light.kelvin = *kelvin;
                    let light = &*light;
                    Self::publish(ctx, light);
                }
            }
            Reply::Done | Reply::Refused(_) => {}
        }
        Some((from, reply))
    }

    /// Serves what arrives until `until`; stops at once with the first
    /// answer from `wanted` that `pick` keeps.
    async fn listen<T>(
        &mut self,
        ctx: &DriverCtx,
        until: Instant,
        wanted: Option<Ipv4Addr>,
        pick: impl Fn(&Reply) -> Option<T>,
    ) -> Option<T> {
        let mut buf = [0u8; 2048];
        loop {
            match tokio::time::timeout_at(until, self.socket.recv_from(&mut buf)).await {
                Err(_) => return None,
                Ok(Ok((n, from))) => {
                    if let Some((at, reply)) = self.datagram(ctx, &buf[..n], from).await
                        && Some(at) == wanted
                        && let Some(found) = pick(&reply)
                    {
                        return Some(found);
                    }
                }
                // Windows reports here a datagram refused by its target.
                Ok(Err(_)) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    }

    /// Carries out an order: refused for a light offline or that cannot do
    /// it, else sent until acknowledged (twice at most), then the state
    /// read back and published, whether or not it is what was asked.
    async fn order(
        &mut self,
        ctx: &DriverCtx,
        native: &str,
        key: &str,
        value: &Value,
    ) -> Result<(), String> {
        let light = self
            .lights
            .get(native)
            .filter(|l| l.online && !l.at.is_unspecified())
            .ok_or_else(|| moli_i18n::tr!("pilotes.wiz.injoignable"))?;
        let (at, kelvin) = (light.at, light.kelvin);
        let family = light
            .family()
            .ok_or_else(|| moli_i18n::tr!("pilotes.wiz.injoignable"))?;
        let order = order(key, value, family, kelvin)?;
        let message = order.message();
        let mut taken = false;
        for _ in 0..2 {
            self.send(at, &message).await;
            let ack = self
                .listen(ctx, Instant::now() + ACK, Some(at), |reply| match reply {
                    Reply::Done => Some(Ok(())),
                    Reply::Refused(why) => Some(Err(why.clone())),
                    _ => None,
                })
                .await;
            match ack {
                Some(Ok(())) => {
                    taken = true;
                    break;
                }
                Some(Err(why)) => return Err(moli_i18n::tr!("pilotes.wiz.refuse", raison = why)),
                None => {}
            }
        }
        self.send(at, &wire::get_pilot()).await;
        let read = self
            .listen(ctx, Instant::now() + READ, Some(at), |reply| match reply {
                Reply::Pilot { pilot, .. } => Some(*pilot),
                _ => None,
            })
            .await;
        if taken || read.is_some_and(|pilot| order.done(&pilot)) {
            Ok(())
        } else {
            Err(moli_i18n::tr!("pilotes.wiz.pas_de_reponse"))
        }
    }

    /// Asks each light its state; one that missed too many is offline.
    async fn poll(&mut self, ctx: &DriverCtx) {
        let ask = wire::get_pilot();
        let mut asks = Vec::new();
        for light in self.lights.values_mut() {
            if light.misses >= MISSES && light.online {
                light.online = false;
                if light.module.is_some() {
                    ctx.set_availability(&ctx.device_id(&light.native), false);
                }
                tracing::warn!(instance = %ctx.instance(), light = %light.native, "wiz unreachable");
            }
            light.misses = light.misses.saturating_add(1);
            if !light.at.is_unspecified() {
                asks.push(light.at);
            }
        }
        for at in asks {
            self.send(at, &ask).await;
        }
    }

    /// Whether to search again soon: a light offline, none known, or a
    /// light published by an earlier run not met in this one.
    fn missing(&self, ctx: &DriverCtx, known: &BTreeSet<DeviceId>) -> bool {
        let met: BTreeSet<DeviceId> = self
            .lights
            .values()
            .filter(|l| l.module.is_some())
            .map(|l| ctx.device_id(&l.native))
            .collect();
        self.lights.is_empty() || self.lights.values().any(|l| !l.online) || !known.is_subset(&met)
    }

    fn status(&self, ctx: &DriverCtx) {
        if self.lights.values().any(|l| l.module.is_some()) {
            ctx.ready();
        } else {
            ctx.wait_for(moli_i18n::tr!("pilotes.wiz.aucune"));
        }
    }
}

async fn run(wiz: &Wiz, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    // Restored readings are stale until a light answers in this run.
    let known: BTreeSet<DeviceId> = ctx.known_devices().into_iter().collect();
    for id in &known {
        ctx.set_availability(id, false);
    }
    // Lights answer to whatever port asked them: any free one will do.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.set_broadcast(true)?;
    let mut session = Session {
        wiz,
        socket,
        lights: BTreeMap::new(),
    };
    // The first search's lights are met before saying ready or waiting.
    session.search().await;
    session
        .listen(ctx, Instant::now() + FIRST_SEARCH, None, |_| None::<()>)
        .await;
    session.status(ctx);
    let after = |session: &Session, ctx: &DriverCtx| {
        Instant::now()
            + if session.missing(ctx, &known) {
                SEARCH_MISSING
            } else {
                SEARCH_AGAIN
            }
    };
    let mut next_search = after(&session, ctx);
    let mut tick = tokio::time::interval(wiz.poll);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut buf = [0u8; 2048];
    loop {
        tokio::select! {
            // Orders first, then the search when it is due, then the poll,
            // then what arrives.
            biased;
            command = ctx.next_command() => {
                let Some(command) = command else { return Ok(()) };
                // <instance>:<identifier>, and an instance has no ':'.
                let id = command.device.id.as_str();
                let native = id.split_once(':').map_or(id, |(_, native)| native).to_owned();
                let result = session.order(ctx, &native, &command.key, &command.value).await;
                command.reply(result);
            }
            () = tokio::time::sleep_until(next_search) => {
                session.search().await;
                next_search = after(&session, ctx);
            }
            _ = tick.tick() => {
                let before = session.lights.values().all(|l| l.online);
                session.poll(ctx).await;
                // A light just gone offline brings the search forward.
                if before && session.lights.values().any(|l| !l.online) {
                    next_search = next_search.min(Instant::now() + SEARCH_MISSING);
                }
                session.status(ctx);
            }
            got = session.socket.recv_from(&mut buf) => {
                match got {
                    Ok((n, from)) => {
                        let bytes = buf[..n].to_vec();
                        session.datagram(ctx, &bytes, from).await;
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tunable_white_takes_white_but_not_colour() {
        let tw = Family::TunableWhite;
        let range = (2700, 6500);
        assert_eq!(
            order("color_temp", &Value::Int(1000), tw, range),
            Ok(Order::Kelvin(2700))
        );
        assert_eq!(
            order("brightness", &Value::Float(55.4), tw, range),
            Ok(Order::Dimming(55))
        );
        assert_eq!(
            order("on", &Value::Bool(false), tw, range),
            Ok(Order::Turn(false))
        );
        assert!(order("color", &Value::from("#ff0000"), tw, range).is_err());
        assert!(order("on", &Value::Int(1), tw, range).is_err());
        assert!(order("brightness", &Value::Bool(true), Family::Socket, range).is_err());
        assert_eq!(
            order("color", &Value::from("#ff1000"), Family::Rgb, range),
            Ok(Order::Color(Rgb {
                r: 255,
                g: 16,
                b: 0
            }))
        );
        assert!(order("color", &Value::from("red"), Family::Rgb, range).is_err());
    }

    #[test]
    fn points_and_values_follow_the_family() {
        let keys = |family| -> Vec<String> {
            points(family, wire::KELVIN)
                .into_iter()
                .map(|p| p.key.to_string())
                .collect()
        };
        assert_eq!(keys(Family::Socket), ["on"]);
        assert_eq!(
            keys(Family::TunableWhite),
            ["on", "brightness", "color_temp"]
        );
        assert_eq!(
            keys(Family::Rgb),
            ["on", "brightness", "color_temp", "color"]
        );
        let pilot = Pilot {
            on: Some(true),
            dimming: Some(40),
            kelvin: Some(2700),
            color: Some(Rgb { r: 1, g: 2, b: 3 }),
        };
        let keys_of =
            |family| -> Vec<&str> { values(&pilot, family).into_iter().map(|(k, _)| k).collect() };
        assert_eq!(
            keys_of(Family::TunableWhite),
            ["on", "brightness", "color_temp"]
        );
        assert_eq!(keys_of(Family::Socket), ["on"]);
    }

    #[test]
    fn the_configuration_is_checked() {
        let config = |text: &str| -> Config { toml::from_str(text).unwrap() };
        assert!(Wiz::new(config("")).is_ok());
        assert!(Wiz::new(config("discovery = false")).is_err());
        assert!(Wiz::new(config("discovery = false\nhosts = [\"192.168.1.20\"]")).is_ok());
        assert!(Wiz::new(config("hosts = [\"lamp.local\"]")).is_err());
        assert!(Wiz::new(config("poll_secs = 0")).is_err());
        assert!(toml::from_str::<Config>("colour = true").is_err());
    }
}
