//! Power Source 0x002F: battery level of a battery-powered device.
//! BatPercentRemaining (0x0C) is in half percents (200 = 100 %). Read-only:
//! a point exists only for an endpoint that lists the attribute.
use super::{Cluster, Report};
use matter_controller::{AttributePath, ReadPath, Value as Tlv};
use moli_core::{Access, Kind, PointSpec, Semantic, Unit, Value};

pub(crate) const POWER_SOURCE: u32 = 0x2f;
const BAT_PERCENT_REMAINING: u32 = 0x0c;
pub(crate) const CLUSTERS: &[u32] = &[POWER_SOURCE];
pub(crate) const DISCOVERY: &[(u32, u32)] = &[];
pub(crate) const METADATA: &[(u32, u32)] = &[];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Power {
    endpoint: u16,
}

impl Power {
    pub(crate) fn discover(ep: u16, report: &Report) -> Option<Self> {
        Cluster::discover(ep, POWER_SOURCE, report)
            .is_some_and(|c| c.attributes.contains(&BAT_PERCENT_REMAINING))
            .then_some(Self { endpoint: ep })
    }

    pub(crate) fn points(&self) -> Vec<PointSpec> {
        vec![PointSpec {
            key: "battery".into(),
            label: moli_i18n::tr!("pilotes.matter.battery").into(),
            kind: Kind::Numeric {
                min: Some(0.0),
                max: Some(100.0),
                step: None,
            },
            access: Access {
                read: true,
                write: false,
            },
            unit: Some(Unit::Percent),
            semantic: Semantic::Battery,
        }]
    }

    /// Always the endpoint the cluster was found on, which may be the root one
    /// rather than the device's own.
    pub(crate) fn paths(&self, _device_ep: u16) -> Vec<ReadPath> {
        vec![ReadPath::concrete(
            self.endpoint,
            POWER_SOURCE,
            BAT_PERCENT_REMAINING,
        )]
    }

    pub(crate) fn update(
        &mut self,
        path: AttributePath,
        value: &Tlv,
    ) -> Vec<(&'static str, Value)> {
        if path.endpoint != self.endpoint
            || path.cluster != POWER_SOURCE
            || path.attribute != BAT_PERCENT_REMAINING
        {
            return Vec::new();
        }
        let reading = match value {
            Tlv::Uint(n) if *n <= 200 => {
                Value::Float(f64::from(u8::try_from(*n).unwrap_or(0)) / 2.0)
            }
            _ => Value::Null,
        };
        vec![("battery", reading)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn path(cluster: u32, attribute: u32) -> AttributePath {
        AttributePath {
            endpoint: 1,
            cluster,
            attribute,
        }
    }
    fn report(attributes: &[u64]) -> Vec<(AttributePath, Tlv)> {
        vec![
            (path(POWER_SOURCE, 0xfffc), Tlv::Uint(2)),
            (path(POWER_SOURCE, 0xfffd), Tlv::Uint(2)),
            (
                path(POWER_SOURCE, 0xfffb),
                Tlv::Array(attributes.iter().copied().map(Tlv::Uint).collect()),
            ),
            (path(POWER_SOURCE, 0xfff9), Tlv::Array(vec![])),
        ]
    }

    #[test]
    fn a_listed_battery_level_becomes_a_read_only_point() {
        let p = Power::discover(1, &report(&[0, 1, 0x0c])).unwrap();
        let points = p.points();
        assert_eq!(points.len(), 1);
        assert_eq!(&*points[0].key, "battery");
        assert!(points[0].access.read && !points[0].access.write);
        assert_eq!(points[0].unit, Some(Unit::Percent));
        assert_eq!(
            Semantic::infer("battery", points[0].unit.as_ref()),
            points[0].semantic
        );
        assert_eq!(p.paths(1).len(), 1);
        // Wired source, or another endpoint: nothing.
        assert!(Power::discover(1, &report(&[0, 1, 0x0b])).is_none());
        assert!(Power::discover(2, &report(&[0x0c])).is_none());
    }

    #[test]
    fn a_root_endpoint_battery_is_read_on_the_root_endpoint() {
        let root: Vec<_> = report(&[0x0c])
            .into_iter()
            .map(|(mut p, v)| {
                p.endpoint = 0;
                (p, v)
            })
            .collect();
        let mut p = Power::discover(0, &root).unwrap();
        // Whatever the device endpoint, the path stays on the source endpoint.
        assert_eq!(p.paths(1), vec![ReadPath::concrete(0, POWER_SOURCE, 0x0c)]);
        let root_path = AttributePath {
            endpoint: 0,
            cluster: POWER_SOURCE,
            attribute: 0x0c,
        };
        assert_eq!(
            p.update(root_path, &Tlv::Uint(100)),
            vec![("battery", Value::Float(50.0))]
        );
        assert!(
            p.update(path(POWER_SOURCE, 0x0c), &Tlv::Uint(100))
                .is_empty()
        );
    }

    #[test]
    fn half_percents_become_percents() {
        let mut p = Power::discover(1, &report(&[0x0c])).unwrap();
        let read = |p: &mut Power, v: Tlv| p.update(path(POWER_SOURCE, 0x0c), &v);
        assert_eq!(
            read(&mut p, Tlv::Uint(200)),
            vec![("battery", Value::Float(100.0))]
        );
        assert_eq!(
            read(&mut p, Tlv::Uint(147)),
            vec![("battery", Value::Float(73.5))]
        );
        assert_eq!(
            read(&mut p, Tlv::Uint(0)),
            vec![("battery", Value::Float(0.0))]
        );
        for v in [Tlv::Null, Tlv::Uint(201), Tlv::Int(5), Tlv::Bool(true)] {
            assert_eq!(read(&mut p, v), vec![("battery", Value::Null)]);
        }
        assert!(
            p.update(path(POWER_SOURCE, 0x0b), &Tlv::Uint(10))
                .is_empty()
        );
        assert!(p.update(path(6, 0x0c), &Tlv::Uint(10)).is_empty());
    }
}
