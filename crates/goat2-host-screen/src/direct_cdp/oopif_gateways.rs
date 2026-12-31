//! The payment gateway frames a card fill may use. They stay closed to every other op.

use super::*;
use std::sync::LazyLock;

static CARD_GATEWAYS: LazyLock<Vec<String>> = LazyLock::new(|| {
    let listed =
        include_str!("../../../../packages/browser-core/src/page-scripts/card_gateways.json");
    let mut hosts: Vec<String> = serde_json::from_str(listed).unwrap_or_default();
    if cfg!(test) {
        // Tests cannot serve pages for the real hosts.
        hosts.push("pay.gateway.localhost".to_owned());
    }
    hosts
});

/// Whether url is on a listed payment gateway, over https and on its usual port. A host the person blocked is not.
pub(super) fn is_card_gateway(url: &str, blocked_hosts: &[String]) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or_default();
    let listed = |entry: &String| {
        let rest = host.strip_suffix(entry.as_str());
        rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    parsed.scheme() == "https"
        && parsed.port().is_none()
        && CARD_GATEWAYS.iter().any(listed)
        && !goat2_contracts::blocked_browser_hosts::url_is_blocked(url, blocked_hosts)
}

/// One payment gateway frame a card fill may use.
pub(crate) struct CardGateway {
    pub(crate) on: TabHandle,
    pub(crate) origin: String,
    /// How many documents are around it.
    pub(crate) depth: usize,
}

/// The payment gateway frames of the page, and whether one was left out because a document around it is not of
/// the card's own https origin.
pub(crate) async fn card_gateways(
    handle: &TabHandle,
    card_origin: &str,
) -> (Vec<CardGateway>, bool) {
    let Some(map) = FrameMap::read(handle).await else {
        return (Vec::new(), false);
    };
    let blocked_hosts = (handle.browser.policy)().blocked_hosts;
    let mut ids: Vec<_> = map.nodes.keys().filter(|id| **id != map.main).collect();
    ids.sort_unstable();
    let (mut gateways, mut left_out) = (Vec::new(), false);
    for id in ids {
        let node = &map.nodes[id];
        if !is_card_gateway(&node.url, &blocked_hosts)
            || !is_card_gateway(&node.origin, &blocked_hosts)
        {
            continue;
        }
        let around: Vec<_> = std::iter::successors(node.parent.as_ref(), |id| {
            map.nodes.get(*id)?.parent.as_ref()
        })
        .take(MAX_FRAME_DEPTH + 1)
        .collect();
        let own = |id: &&String| map.nodes.get(*id).is_some_and(|n| n.origin == card_origin);
        let session = map.sessions.get(id);
        match session {
            Some(session_id)
                if card_origin.starts_with("https://")
                    && around.last() == Some(&&map.main)
                    && around.iter().all(own)
                    && gateways.len() < MAX_FRAMES =>
            {
                gateways.push(CardGateway {
                    on: handle.scoped(FrameScope {
                        frame_id: id.clone(),
                        session_id: session_id.clone(),
                        loader_id: node.loader.clone(),
                        card_gateway: true,
                    }),
                    origin: node.origin.clone(),
                    depth: around.len(),
                });
            }
            _ => left_out = true,
        }
    }
    (gateways, left_out)
}
