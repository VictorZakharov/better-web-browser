//! Which of this computer's addresses a connection uses.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

/// Public addresses that stand for "somewhere on the Internet". Nothing is sent to them.
const FAR: [SocketAddr; 2] = [
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), 53),
    SocketAddr::new(
        IpAddr::V6(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888)),
        53,
    ),
];

/// The addresses that the default routes use. Others, such as those of virtual networks, would
/// tell a page more about the computer than it needs.
/// https://www.rfc-editor.org/rfc/rfc8828#section-5.2
pub(super) fn addresses(loopback: bool) -> Vec<IpAddr> {
    let found: Vec<IpAddr> = FAR
        .iter()
        .filter(|_| !loopback)
        .filter_map(|far| route(*far))
        .collect();
    if found.is_empty() {
        return vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];
    }
    found
}

fn route(far: SocketAddr) -> Option<IpAddr> {
    let any: IpAddr = match far {
        SocketAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        SocketAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = UdpSocket::bind((any, 0)).ok()?;
    // This only picks a route.
    socket.connect(far).ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_unspecified() && !address.is_loopback()).then_some(address)
}
