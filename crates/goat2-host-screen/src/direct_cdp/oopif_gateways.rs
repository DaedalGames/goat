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

/// Where the page shows an <iframe> (this) in page coordinates, with the address the page gave it and whether the page or
/// that address says it is for a gift, loyalty or voucher card. Null when a person cannot see it: hidden, tiny, off the
/// page or cut away by a collapsed panel. Same-origin frames around it are followed outwards.
const FRAME_SHOWN_FN: &str = r#"function () {
  var other = /(?:gift|loyalty)[-_ ]?card(?![-_ ]?(?:order|checkout|page|purchase|billing|shop|store))|voucher|coupon/i;
  var address = new URL(this.src, this.baseURI);
  var gift = other.test(address.pathname) || /[?&#](?:type|brand|component|variant)=(?:gift|loyalty|voucher)/i.test(address.search + address.hash);
  function outside(el) {
    var root = el.getRootNode();
    return el.assignedSlot || el.parentElement || (root && root.host) || null;
  }
  var x = 0, y = 0;
  for (var at = this, hops = 0; hops < 8; hops += 1) {
    var win = at.isConnected && at.ownerDocument.defaultView;
    if (!win || !at.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return null;
    var r = at.getBoundingClientRect();
    var box = { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
    var position = win.getComputedStyle(at).position, level = 0;
    for (var up = at; up && up !== at.ownerDocument.body; up = outside(up), level += 1) {
      if (level < 6) gift = gift || other.test([up.id, up.getAttribute("class"), up.getAttribute("name"), up.title, up.getAttribute("aria-label")].join(" "));
      if (level === 0) continue;
      var style = win.getComputedStyle(up), b = up.getBoundingClientRect();
      // A fixed or absolute box is cut only by the boxes that hold it.
      var holds = style.transform !== "none" || (position === "fixed" ? false : position !== "absolute" || style.position !== "static");
      if (!holds || style.display === "contents") continue;
      position = style.position;
      if (style.overflowX === "visible" && style.overflowY === "visible") continue;
      if (b.width < 10 || b.height < 10) return null;
      // What a scroll box has scrolled away can be scrolled back.
      var away = box.right <= b.left || box.left >= b.right || box.bottom <= b.top || box.top >= b.bottom;
      if (away && /auto|scroll/.test(style.overflowX + style.overflowY)) box = { left: b.left, top: b.top, right: b.right, bottom: b.bottom };
      else box = { left: Math.max(box.left, b.left), top: Math.max(box.top, b.top), right: Math.min(box.right, b.right), bottom: Math.min(box.bottom, b.bottom) };
    }
    if (box.right - box.left < 10 || box.bottom - box.top < 10 || box.right + win.scrollX <= 0 || box.bottom + win.scrollY <= 0) return null;
    x += r.left + win.scrollX; y += r.top + win.scrollY;
    at = win.frameElement;
    if (!at) return { x: x, y: y, src: address.href, gift: gift };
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

#[derive(Default)]
pub(crate) struct CardGateways {
    /// The frames a person can see, from top to bottom.
    pub(crate) shown: Vec<CardGateway>,
    /// A gateway frame was left out: a document around it is not of the card's own https origin, or the page did not
    /// put the gateway there itself.
    pub(crate) left_out: bool,
    /// A gateway frame did not say what it is, so nothing is known about the others either.
    pub(crate) silent: bool,
}

/// The payment gateway frames of the page.
pub(crate) async fn card_gateways(handle: &TabHandle, card_origin: &str) -> CardGateways {
    let mut found = CardGateways::default();
    let Some(map) = FrameMap::read(handle).await else {
        found.silent = true;
        return found;
    };
    let blocked_hosts = (handle.browser.policy)().blocked_hosts;
    let attached = handle
        .with_tab(|t| t.frame_sessions.clone())
        .unwrap_or_default();
    {
        let state = handle
            .browser
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        found.silent = attached
            .keys()
            .filter(|id| !map.nodes.contains_key(*id))
            .any(|id| {
                let url = state.frames.url.get(id);
                url.is_some_and(|url| is_card_gateway(url, &blocked_hosts))
            });
    }
    let mut placed = Vec::new();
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
            found.left_out = true;
            continue;
        }
        let Some(session_id) = map.sessions.get(id).filter(|_| placed.len() < MAX_FRAMES) else {
            found.silent = true;
            continue;
        };
        let Some(place) = measure(handle, id, FRAME_SHOWN_FN).await else {
            continue;
        };
        if place["gift"] == true {
            continue;
        }
        if !place["src"]
            .as_str()
            .is_some_and(|src| is_card_gateway(src, &blocked_hosts))
        {
            found.left_out = true;
            continue;
        }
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
        placed.push(((at("y"), at("x")), gateway));
    }
    placed.sort_by(|(a, _), (b, _)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    found.shown = placed.into_iter().map(|(_, gateway)| gateway).collect();
    found
}
