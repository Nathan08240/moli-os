//! The messages of WiZ's local API, and nothing else: no socket here.
//!
//! Every message is one UDP datagram holding one JSON object,
//! `{"method":…,"params":{…}}`, sent to port 38899 of a light (or of the
//! broadcast address, to find them). A light answers to the address and
//! port it was asked from: `{"method":…,"env":…,"result":{…}}`, or
//! `{"method":…,"error":{"code":…,"message":…}}`. An order (`setPilot`)
//! is acknowledged with `{"result":{"success":true}}`; what the light then
//! does is read with `getPilot`, whose answer carries its MAC address.

use serde::Deserialize;
use serde_json::{Value, json};

/// Where lights listen, and answer from.
pub const PORT: u16 = 38899;
/// The colour temperatures assumed when a light does not tell its own.
pub const KELVIN: (u16, u16) = (2200, 6500);
/// The dimming a light takes, in percent: below 10 it refuses the order.
pub const DIMMING: (u8, u8) = (10, 100);

/// A colour as the lights take it. The brightness is its own value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    /// `#rrggbb`.
    #[must_use]
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// From `#rrggbb`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.trim().strip_prefix('#')?;
        if digits.len() != 6 || !digits.is_ascii() {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
        Some(Self {
            r: channel(0)?,
            g: channel(2)?,
            b: channel(4)?,
        })
    }
}

/// What a light can do, from its module name (`ESP01_SHTW1C_31`): the
/// family is the part after `SH` (or the word `SOCKET`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// On and off only.
    Socket,
    /// On, off and dimming.
    Dimmable,
    /// A tunable white: dimming and colour temperature.
    TunableWhite,
    /// Colour, white and dimming.
    Rgb,
}

impl Family {
    /// The family a module name says; an unknown name is taken as a
    /// dimmable light (on, off, dimming), never as more than that.
    #[must_use]
    pub fn of(module: &str) -> Self {
        let module = module.to_ascii_uppercase();
        if module.contains("SOCKET") {
            Self::Socket
        } else if module.contains("RGB") {
            Self::Rgb
        } else if module.contains("SHTW") {
            Self::TunableWhite
        } else {
            Self::Dimmable
        }
    }

    #[must_use]
    pub fn dims(self) -> bool {
        self != Self::Socket
    }

    #[must_use]
    pub fn whites(self) -> bool {
        matches!(self, Self::TunableWhite | Self::Rgb)
    }

    #[must_use]
    pub fn colours(self) -> bool {
        self == Self::Rgb
    }
}

/// What a light says of its state in a `getPilot`. A field it left out is
/// `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pilot {
    pub on: Option<bool>,
    /// Percent.
    pub dimming: Option<u8>,
    /// Kelvins, when the light shows a white.
    pub kelvin: Option<u16>,
    /// When the light shows a colour.
    pub color: Option<Rgb>,
}

/// What a light may send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Its state, and its MAC address (lower case hexadecimal digits).
    Pilot { mac: String, pilot: Pilot },
    /// Its module name, from `getSystemConfig`.
    System { mac: String, module: String },
    /// The colour temperatures it takes, from `getModelConfig`.
    Range { kelvin: (u16, u16) },
    /// An order taken.
    Done,
    /// An order refused, and why.
    Refused(String),
}

/// An order to a light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Turn(bool),
    /// Percent, clamped to [`DIMMING`].
    Dimming(u8),
    Color(Rgb),
    /// A white of this many kelvins.
    Kelvin(u16),
}

impl Order {
    /// The datagram that carries it. Every order but `Turn(false)` also
    /// switches the light on, as a dimmer does.
    #[must_use]
    pub fn message(self) -> Vec<u8> {
        let params = match self {
            Self::Turn(on) => json!({ "state": on }),
            Self::Dimming(percent) => {
                json!({ "state": true, "dimming": percent.clamp(DIMMING.0, DIMMING.1) })
            }
            Self::Color(Rgb { r, g, b }) => json!({ "state": true, "r": r, "g": g, "b": b }),
            Self::Kelvin(kelvin) => json!({ "state": true, "temp": kelvin }),
        };
        message("setPilot", &params)
    }

    /// Whether a reading shows the order carried out.
    #[must_use]
    pub fn done(self, pilot: &Pilot) -> bool {
        match self {
            Self::Turn(on) => pilot.on == Some(on),
            Self::Dimming(percent) => pilot.dimming == Some(percent.clamp(DIMMING.0, DIMMING.1)),
            Self::Color(rgb) => pilot.color == Some(rgb),
            Self::Kelvin(kelvin) => pilot.kelvin.is_some_and(|k| k.abs_diff(kelvin) <= 100),
        }
    }
}

fn message(method: &str, params: &Value) -> Vec<u8> {
    json!({ "method": method, "params": params })
        .to_string()
        .into_bytes()
}

/// Asks a light its state (sent to the broadcast address, it finds them).
#[must_use]
pub fn get_pilot() -> Vec<u8> {
    message("getPilot", &json!({}))
}

/// Asks a light its module name.
#[must_use]
pub fn get_system_config() -> Vec<u8> {
    message("getSystemConfig", &json!({}))
}

/// Asks a light the colour temperatures it takes (newer firmwares only).
#[must_use]
pub fn get_model_config() -> Vec<u8> {
    message("getModelConfig", &json!({}))
}

#[derive(Deserialize)]
struct Envelope {
    method: String,
    result: Option<Value>,
    error: Option<Error>,
}

#[derive(Deserialize)]
struct Error {
    message: Option<String>,
}

/// A MAC address as the lights give it: 12 hexadecimal digits.
fn mac(result: &Value) -> Option<String> {
    let mac = result.get("mac")?.as_str()?.to_ascii_lowercase();
    (mac.len() == 12 && mac.chars().all(|c| c.is_ascii_hexdigit())).then_some(mac)
}

fn small<T: TryFrom<u64>>(result: &Value, key: &str) -> Option<T> {
    T::try_from(result.get(key)?.as_u64()?).ok()
}

fn pilot(result: &Value) -> Pilot {
    let channel = |key| small::<u8>(result, key);
    let color = match (channel("r"), channel("g"), channel("b")) {
        (Some(r), Some(g), Some(b)) => Some(Rgb { r, g, b }),
        _ => None,
    };
    Pilot {
        on: result.get("state").and_then(Value::as_bool),
        dimming: small::<u8>(result, "dimming").filter(|d| *d <= 100),
        kelvin: small::<u16>(result, "temp").filter(|k| *k > 0),
        color,
    }
}

/// The colour temperatures in a `getModelConfig`: `cctRange` gives four
/// kelvins, the outer two are the light's range.
fn range(result: &Value) -> Option<(u16, u16)> {
    let kelvins: Vec<u16> = result
        .get("cctRange")?
        .as_array()?
        .iter()
        .filter_map(|k| u16::try_from(k.as_u64()?).ok())
        .collect();
    let (min, max) = (*kelvins.iter().min()?, *kelvins.iter().max()?);
    (1000 <= min && min < max && max <= 10000).then_some((min, max))
}

/// What a datagram says, if it is a light's answer at all.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<Reply> {
    let envelope: Envelope = serde_json::from_slice(bytes).ok()?;
    if let Some(error) = envelope.error {
        return Some(Reply::Refused(error.message.unwrap_or_default()));
    }
    let result = envelope.result?;
    match envelope.method.as_str() {
        "getPilot" => Some(Reply::Pilot {
            mac: mac(&result)?,
            pilot: pilot(&result),
        }),
        "getSystemConfig" => Some(Reply::System {
            mac: mac(&result)?,
            module: result.get("moduleName")?.as_str()?.to_owned(),
        }),
        "getModelConfig" => Some(Reply::Range {
            kelvin: range(&result)?,
        }),
        "setPilot" => {
            if result.get("success").and_then(Value::as_bool) == Some(true) {
                Some(Reply::Done)
            } else {
                Some(Reply::Refused(String::new()))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real answers of a Tunable White bulb, its MAC address replaced.
    const PILOT: &str = include_str!("../../../integrations/wiz/fixtures/get-pilot.json");
    const SYSTEM: &str = include_str!("../../../integrations/wiz/fixtures/get-system-config.json");
    const MODEL: &str = include_str!("../../../integrations/wiz/fixtures/get-model-config.json");

    #[test]
    fn a_real_tunable_white_is_read() {
        assert_eq!(
            decode(PILOT.as_bytes()),
            Some(Reply::Pilot {
                mac: "aabbccddeeff".into(),
                pilot: Pilot {
                    on: Some(true),
                    dimming: Some(30),
                    kelvin: Some(2000),
                    color: None,
                },
            })
        );
        let Some(Reply::System { module, .. }) = decode(SYSTEM.as_bytes()) else {
            panic!("no module");
        };
        assert_eq!(Family::of(&module), Family::TunableWhite);
        assert_eq!(
            decode(MODEL.as_bytes()),
            Some(Reply::Range {
                kelvin: (2000, 5000)
            })
        );
    }

    #[test]
    fn a_white_reading_is_read() {
        let reply = br#"{"method":"getPilot","env":"pro","result":{"mac":"AABBCCDDEEFF","rssi":-60,"state":true,"sceneId":0,"temp":2700,"dimming":42}}"#;
        assert_eq!(
            decode(reply),
            Some(Reply::Pilot {
                mac: "aabbccddeeff".into(),
                pilot: Pilot {
                    on: Some(true),
                    dimming: Some(42),
                    kelvin: Some(2700),
                    color: None,
                },
            })
        );
    }

    #[test]
    fn a_colour_reading_is_read() {
        let reply = br#"{"method":"getPilot","env":"pro","result":{"mac":"aabbccddeeff","state":false,"sceneId":0,"r":255,"g":16,"b":0,"c":0,"w":0,"dimming":100}}"#;
        let Some(Reply::Pilot { pilot, .. }) = decode(reply) else {
            panic!("not a reading");
        };
        assert_eq!(pilot.on, Some(false));
        assert_eq!(pilot.color.map(Rgb::hex).as_deref(), Some("#ff1000"));
        assert_eq!(pilot.kelvin, None);
    }

    #[test]
    fn a_reading_without_a_true_mac_is_not_a_light() {
        for bad in [
            br#"{"method":"getPilot","result":{"state":true}}"#.as_slice(),
            br#"{"method":"getPilot","result":{"mac":"aabbcc","state":true}}"#,
            br#"{"method":"getPilot","result":{"mac":"aabbccddeegg","state":true}}"#,
            b"not json",
            br#"{"method":"registration","result":{"mac":"aabbccddeeff"}}"#,
        ] {
            assert_eq!(decode(bad), None, "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn acknowledgements_and_refusals_are_told_apart() {
        assert_eq!(
            decode(br#"{"method":"setPilot","env":"pro","result":{"success":true}}"#),
            Some(Reply::Done)
        );
        assert_eq!(
            decode(br#"{"method":"setPilot","env":"pro","error":{"code":-32600,"message":"Invalid Request"}}"#),
            Some(Reply::Refused("Invalid Request".into()))
        );
    }

    #[test]
    fn the_module_and_the_range_are_read() {
        assert_eq!(
            decode(br#"{"method":"getSystemConfig","env":"pro","result":{"mac":"aabbccddeeff","homeId":1,"roomId":2,"moduleName":"ESP01_SHTW1C_31","fwVersion":"1.0.0"}}"#),
            Some(Reply::System {
                mac: "aabbccddeeff".into(),
                module: "ESP01_SHTW1C_31".into(),
            })
        );
        assert_eq!(
            decode(br#"{"method":"getModelConfig","env":"pro","result":{"cctRange":[2200,2700,6500,6500]}}"#),
            Some(Reply::Range {
                kelvin: (2200, 6500)
            })
        );
        assert_eq!(
            decode(br#"{"method":"getModelConfig","result":{"cctRange":[6500,6500]}}"#),
            None
        );
    }

    #[test]
    fn a_family_comes_from_the_module_name() {
        assert_eq!(Family::of("ESP01_SHTW1C_31"), Family::TunableWhite);
        assert_eq!(Family::of("ESP01_SHRGB1C_31"), Family::Rgb);
        assert_eq!(Family::of("ESP01_SHDW1_31"), Family::Dimmable);
        assert_eq!(Family::of("ESP10_SOCKET_06"), Family::Socket);
        assert_eq!(Family::of(""), Family::Dimmable);
        assert!(Family::Rgb.colours() && Family::Rgb.whites());
        assert!(Family::TunableWhite.whites() && !Family::TunableWhite.colours());
        assert!(!Family::Socket.dims());
    }

    #[test]
    fn orders_say_what_they_ask_and_see_it_done() {
        let text = |o: Order| String::from_utf8(o.message()).unwrap();
        assert_eq!(
            text(Order::Turn(false)),
            r#"{"method":"setPilot","params":{"state":false}}"#
        );
        assert_eq!(
            text(Order::Dimming(3)),
            r#"{"method":"setPilot","params":{"dimming":10,"state":true}}"#
        );
        assert_eq!(
            text(Order::Kelvin(3000)),
            r#"{"method":"setPilot","params":{"state":true,"temp":3000}}"#
        );
        let warm = Pilot {
            on: Some(true),
            dimming: Some(10),
            kelvin: Some(2950),
            color: None,
        };
        assert!(Order::Kelvin(3000).done(&warm));
        assert!(Order::Dimming(3).done(&warm));
        assert!(!Order::Turn(false).done(&warm));
        assert!(!Order::Color(Rgb { r: 1, g: 2, b: 3 }).done(&warm));
    }
}
