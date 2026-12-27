//! The port of a server: found from its key, so that the same server gets the same address each time.

use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

const FIRST: u16 = 19_000;
const COUNT: u16 = 10_000;
/// A listener on this machine answers at once.
const PROBE: Duration = Duration::from_millis(100);

/// The ports to try for a key, best first.
pub(super) fn candidates(dedup_key: &str) -> impl Iterator<Item = u16> {
    let start = u16::try_from(fnv1a64(dedup_key.as_bytes()) % u64::from(COUNT)).unwrap_or(0);
    (0..COUNT).map(move |step| FIRST + (start + step) % COUNT)
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Nobody listens on it. Whoever does is left alone.
pub(super) fn is_free(port: u16) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    // Some systems allow this bind beside a listener on every address. The connection finds that one.
    TcpListener::bind(address).is_ok() && TcpStream::connect_timeout(&address, PROBE).is_err()
}

pub(super) fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_always_gives_the_same_ports_in_range() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        let ports: Vec<u16> = candidates("key").collect();
        assert_eq!(ports, candidates("key").collect::<Vec<_>>());
        assert_eq!(u64::from(ports[0]), 19_000 + fnv1a64(b"key") % 10_000);
        assert!(ports.iter().all(|port| (19_000..=28_999).contains(port)));
        assert_eq!(
            ports.iter().collect::<std::collections::HashSet<_>>().len(),
            10_000
        );
    }

    #[test]
    fn a_port_with_a_listener_is_not_free() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(!is_free(port));
        drop(listener);
        assert!(is_free(port));
    }
}
