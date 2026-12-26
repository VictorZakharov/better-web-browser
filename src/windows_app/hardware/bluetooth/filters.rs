//! Which devices a page's filters admit to the chooser.
//! https://webbluetoothcg.github.io/web-bluetooth/#dfn-matches-the-filter

use better_web_browser::renderer_protocol::BluetoothFilter;
use std::collections::{BTreeMap, BTreeSet};

/// What a device has said about itself so far. It spreads this over several advertisements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Advertised {
    pub(super) name: Option<String>,
    pub(super) services: BTreeSet<String>,
    pub(super) manufacturers: BTreeMap<u16, Vec<u8>>,
}

pub(in super::super) struct Wanted {
    pub(in super::super) filters: Vec<BluetoothFilter>,
    pub(in super::super) exclusions: Vec<BluetoothFilter>,
    pub(in super::super) accept_all: bool,
}

impl Wanted {
    pub(super) fn admits(&self, device: &Advertised) -> bool {
        (self.accept_all || self.filters.iter().any(|filter| matches(filter, device)))
            && !self.exclusions.iter().any(|filter| matches(filter, device))
    }
}

fn matches(filter: &BluetoothFilter, device: &Advertised) -> bool {
    let name = device.name.as_deref();
    filter
        .name
        .as_deref()
        .is_none_or(|wanted| name == Some(wanted))
        && filter
            .name_prefix
            .as_deref()
            .is_none_or(|prefix| name.is_some_and(|name| name.starts_with(prefix)))
        && filter
            .services
            .iter()
            .all(|service| device.services.contains(service))
        && filter.manufacturers.iter().all(|wanted| {
            device
                .manufacturers
                .get(&wanted.company)
                .is_some_and(|data| {
                    data.len() >= wanted.prefix.0.len()
                        && data
                            .iter()
                            .zip(&wanted.prefix.0)
                            .zip(&wanted.mask.0)
                            .all(|((byte, prefix), mask)| byte & mask == prefix & mask)
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use better_web_browser::renderer_protocol::{Base64Bytes, BluetoothManufacturerFilter};

    fn band() -> Advertised {
        Advertised {
            name: Some("Band 7".into()),
            services: ["heart".to_string(), "battery".to_string()].into(),
            manufacturers: [(0x004c, vec![0x12, 0x34, 0x56])].into(),
        }
    }

    fn admits(filters: Vec<BluetoothFilter>, exclusions: Vec<BluetoothFilter>) -> bool {
        Wanted {
            accept_all: filters.is_empty(),
            filters,
            exclusions,
        }
        .admits(&band())
    }

    fn named(name: &str) -> BluetoothFilter {
        BluetoothFilter {
            name: Some(name.into()),
            ..Default::default()
        }
    }

    fn prefixed(prefix: &str) -> BluetoothFilter {
        BluetoothFilter {
            name_prefix: Some(prefix.into()),
            ..Default::default()
        }
    }

    fn made(prefix: &[u8], mask: &[u8]) -> BluetoothFilter {
        BluetoothFilter {
            manufacturers: vec![BluetoothManufacturerFilter {
                company: 0x004c,
                prefix: Base64Bytes(prefix.into()),
                mask: Base64Bytes(mask.into()),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn one_filter_has_to_match_in_full_and_no_exclusion_may() {
        assert!(admits(vec![], vec![]));
        assert!(admits(vec![named("Other"), prefixed("Band")], vec![]));
        assert!(!admits(vec![named("Band")], vec![]));
        let mut both = prefixed("Band");
        both.services = vec!["heart".into(), "battery".into()];
        assert!(admits(vec![both.clone()], vec![]));
        both.services.push("lamp".into());
        assert!(!admits(vec![both], vec![]));
        assert!(!admits(vec![prefixed("Band")], vec![named("Band 7")]));
        assert!(admits(vec![prefixed("Band")], vec![named("Band 8")]));
    }

    #[test]
    fn manufacturer_data_matches_by_masked_prefix() {
        assert!(admits(vec![made(&[], &[])], vec![]));
        assert!(admits(vec![made(&[0x12, 0x30], &[0xff, 0xf0])], vec![]));
        assert!(!admits(vec![made(&[0x12, 0x30], &[0xff, 0xff])], vec![]));
        assert!(!admits(vec![made(&[0; 4], &[0; 4])], vec![]));
    }
}
