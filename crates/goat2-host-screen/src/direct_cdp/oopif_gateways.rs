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

/// Where the page shows an <iframe> (this), in page coordinates, or null when a person cannot see it: hidden, tiny, off
/// the page or cut away by a collapsed panel. Same-origin frames around it are followed outwards.
const FRAME_SHOWN_FN: &str = r#"function () {
  var x = 0, y = 0;
  for (var at = this, hops = 0; hops < 8; hops += 1) {
    var win = at.isConnected && at.ownerDocument.defaultView;
    if (!win || !at.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return null;
    var r = at.getBoundingClientRect();
    var box = { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
    for (var up = at.parentElement; up && up !== at.ownerDocument.body; up = up.parentElement) {
      var style = win.getComputedStyle(up), b = up.getBoundingClientRect();
      if (/hidden|clip/.test(style.overflowX)) { box.left = Math.max(box.left, b.left); box.right = Math.min(box.right, b.right); }
      if (/hidden|clip/.test(style.overflowY)) { box.top = Math.max(box.top, b.top); box.bottom = Math.min(box.bottom, b.bottom); }
    }
    if (box.right - box.left < 10 || box.bottom - box.top < 10 || box.right + win.scrollX <= 0 || box.bottom + win.scrollY <= 0) return null;
    x += r.left + win.scrollX; y += r.top + win.scrollY;
    at = win.frameElement;
    if (!at) return { x: x, y: y };
  }
  return null;
}"#;

/// One payment gateway frame a card fill may use.
pub(crate) struct CardGateway {
    pub(crate) on: TabHandle,
    pub(crate) origin: String,
    /// How many documents are around it.
    pub(crate) depth: usize,
}

/// The payment gateway frames the page shows, from top to bottom, and whether one was left out because a document
/// around it is not of the card's own https origin.
pub(crate) async fn card_gateways(
    handle: &TabHandle,
    card_origin: &str,
) -> (Vec<CardGateway>, bool) {
    let Some(map) = FrameMap::read(handle).await else {
        return (Vec::new(), false);
    };
    let blocked_hosts = (handle.browser.policy)().blocked_hosts;
    let (mut shown, mut left_out) = (Vec::new(), false);
    for (id, node) in &map.nodes {
        if *id == map.main
            || !is_card_gateway(&node.url, &blocked_hosts)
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
        if !card_origin.starts_with("https://")
            || around.last() != Some(&&map.main)
            || !around.iter().all(own)
        {
            left_out = true;
            continue;
        }
        let Some(session_id) = map.sessions.get(id).filter(|_| shown.len() < MAX_FRAMES) else {
            continue;
        };
        let Some(place) = measure(handle, id, FRAME_SHOWN_FN).await else {
            continue;
        };
        let at = |key: &str| place[key].as_f64().unwrap_or_default();
        let gateway = CardGateway {
            on: handle.scoped(FrameScope {
                frame_id: id.clone(),
                session_id: session_id.clone(),
                loader_id: node.loader.clone(),
                card_gateway: true,
            }),
            origin: node.origin.clone(),
            depth: around.len(),
        };
        shown.push(((at("y"), at("x")), gateway));
    }
    shown.sort_by(|(a, _), (b, _)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    (
        shown.into_iter().map(|(_, gateway)| gateway).collect(),
        left_out,
    )
}
