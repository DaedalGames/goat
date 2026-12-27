//! The issuer-to-relay seam: the room an entitlement is signed for against the room a relay serves
//! (`--entitlement-room`). It replaces the run of Go's `TestRelayServeIssuerRoomIsolation` from goat2-host's seam tests.

use goat2_pen_proto::identity::PenIdentity;
use goat2_pen_relay::policy::entitlement::{Entitlement, sign_entitlement};
use goat2_pen_relay::serve::server::{EntitlementOptions, ServeOptions, TlsMode, serve_on};
use goat2_pen_relay::{CoreRelayFactory, NoHooks};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// A relay that serves one room takes the uplink of an entitlement signed for that room and refuses one signed by the same
/// issuer for another: the room is compared to the signed claim, through the relay `goat2-pen-rust relay serve` runs.
#[tokio::test]
async fn configured_entitlement_room_is_compared_to_signed_room() {
    const ROOM_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaa";
    const ROOM_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbb";
    let issuer_seed = [7u8; 32];
    let issuer = PenIdentity::from_seeds(issuer_seed, [8u8; 32]).unwrap();
    let mut opts = ServeOptions::new("127.0.0.1:0", TlsMode::Plain);
    opts.config.policy.require_entitlement = true;
    opts.entitlement = Some(EntitlementOptions {
        keys: [("k".to_owned(), *issuer.sign_pub())].into(),
        room: ROOM_A.to_owned(),
        ..EntitlementOptions::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let relay = tokio::spawn(async move {
        let until = async move {
            let _ = stopped.await;
        };
        let hooks = std::sync::Arc::new(NoHooks);
        serve_on(opts, listener, until, |_| {}, hooks, &CoreRelayFactory).await
    });

    let node = PenIdentity::generate().unwrap().node_id();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    for (room, want) in [
        (Some(ROOM_A), "HTTP/1.1 101 "),
        (Some(ROOM_B), "HTTP/1.1 403 "),
        (Some(""), "HTTP/1.1 403 "),
        (None, "HTTP/1.1 403 "),
    ] {
        let bearer = room.map_or_else(String::new, |room| {
            let claims = Entitlement {
                account_id: "account".into(),
                node_id: node.clone(),
                room: room.into(),
                relay_allowed: true,
                expires_at: now + 3600,
                ..Entitlement::default()
            };
            let token = sign_entitlement(&issuer_seed, "k", &claims).unwrap();
            format!("Authorization: Bearer {token}\r\n")
        });
        let mut socket = tokio::net::TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "GET /v1/node/{node} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{bearer}\r\n"
        );
        socket.write_all(request.as_bytes()).await.unwrap();
        let mut status = vec![0u8; want.len()];
        socket.read_exact(&mut status).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&status), want, "room {room:?}");
    }
    let _ = stop.send(());
    relay.await.unwrap().unwrap();
}
