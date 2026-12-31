//! Paired browsers over Pen: the `goat2-chrome` service (pen/protocol/CONTRACT.md "Browser clients").
//!
//! The service is registered only while a browser is paired, with exactly the paired keys, and never shares the client
//! list of the phones. Who a browser is and what it may do stays with the caller, which gets the streams.

use goat2_host_peer::pen_retry::{RETRY, Reopens};
use goat2_mesh::pen::{
    Delivery, DeliveryPin, PenNode, RegistrationEvent, ServiceFrom, ServiceKey, Snapshot,
    SnapshotWatch, listen_deliveries, register, watch_snapshots,
};
use tokio::sync::{mpsc, watch};

use crate::pen_snapshot::node_info;
use crate::phones::NodeInfo;

pub const SERVICE: &str = "goat2-chrome";

/// A list id and Noise key for each browser.
pub type Listed = Vec<(String, String)>;

/// Runs until dropped, which ends the registration and every session under it. `listed` reads the paired browsers from
/// `state`. `on_node` hears where browsers can dial this node, and None while they cannot.
pub async fn run<T>(
    node: PenNode,
    mut state: watch::Receiver<T>,
    listed: fn(&T) -> Listed,
    on_node: impl Fn(Option<NodeInfo>),
    streams: mpsc::Sender<(String, Delivery)>,
) {
    loop {
        if state
            .wait_for(|state| !listed(state).is_empty())
            .await
            .is_err()
        {
            return;
        }
        if node.check_channel().is_ok()
            && !node.left_mesh()
            && let Err(why) = session(&node, &mut state, listed, &on_node, &streams).await
        {
            tracing::debug!(%why, "pen service goat2-chrome ended");
        }
        on_node(None);
        tokio::time::sleep(RETRY).await;
    }
}

async fn session<T>(
    node: &PenNode,
    state: &mut watch::Receiver<T>,
    listed: fn(&T) -> Listed,
    on_node: &impl Fn(Option<NodeInfo>),
    streams: &mpsc::Sender<(String, Delivery)>,
) -> Result<(), String> {
    let (mut watched, mut snapshot) = watch_node(node).await?;
    let mut reopens = Reopens::default();
    let key = ServiceKey::random();
    let (_pin, pin) = watch::channel(DeliveryPin {
        channel: node.channel,
        key: key.clone(),
        name: SERVICE.into(),
        mesh: snapshot.mesh.clone(),
        self_id: snapshot.self_id.clone(),
    });
    let mut listener = listen_deliveries(pin).await.map_err(|e| e.to_string())?;
    let mut registration = register(node, SERVICE, listener.port, &key)
        .await
        .map_err(|e| e.to_string())?;
    let (mut generation, mut sent) = (0, Listed::new());
    loop {
        let list = listed(&state.borrow_and_update());
        if list.is_empty() {
            return Ok(());
        }
        if list != sent {
            generation += 1;
            // Refused by a node older than v1.22, and for a key that is, or was, a machine's.
            registration
                .set_clients(generation, &list)
                .await
                .map_err(|e| e.to_string())?;
            sent = list;
        }
        on_node(node_info(node, &snapshot));
        tokio::select! {
            changed = state.changed() => changed.map_err(|e| e.to_string())?,
            delivery = listener.deliveries.recv() => {
                let delivery = delivery.ok_or("the delivery listener closed")?;
                // Any machine of the mesh can call the service too. Only a listed browser gets through.
                if let ServiceFrom::Client(client) = &delivery.identity.from
                    && !client.account_verified
                    && sent.iter().any(|(id, key)| *id == client.id && *key == client.noise_pub)
                {
                    let _ = streams.try_send((client.id.clone(), delivery));
                }
            }
            event = registration.events.recv() => {
                if matches!(event, None | Some(RegistrationEvent::Closed | RegistrationEvent::Replaced { .. })) {
                    return Err("the registration ended".into());
                }
            }
            next = watched.snapshots.recv() => {
                let next = match next {
                    Some(next) => next,
                    // The node ends a watch that fell behind. The registration and its sessions stay.
                    None => {
                        let wait = reopens.next(std::time::Instant::now());
                        tokio::time::sleep(wait.ok_or("the snapshot watch kept ending")?).await;
                        let next;
                        (watched, next) = watch_node(node).await?;
                        next
                    }
                };
                if (&next.mesh, &next.self_id) != (&snapshot.mesh, &snapshot.self_id) {
                    return Err("the node's mesh or identity changed".into());
                }
                snapshot = next;
            }
        }
    }
}

async fn watch_node(node: &PenNode) -> Result<(SnapshotWatch, Snapshot), String> {
    let mut watch = watch_snapshots(node).await.map_err(|e| e.to_string())?;
    let first = watch.snapshots.recv().await;
    match first {
        Some(first) if !first.mesh.is_empty() && !first.self_id.is_empty() => Ok((watch, first)),
        _ => Err("this node is in no mesh".into()),
    }
}
