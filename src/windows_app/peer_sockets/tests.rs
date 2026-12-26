use super::interfaces;
use std::net::{IpAddr, Ipv4Addr};

#[test]
fn hidden_automation_stays_on_this_computer() {
    assert_eq!(
        interfaces::addresses(true),
        [IpAddr::V4(Ipv4Addr::LOCALHOST)]
    );
}
