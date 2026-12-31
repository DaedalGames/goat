//! Card fields inside payment gateway frames. An agent never sees these frames: a card fill finds them itself. Each one
//! is asked, without any value, which parts of a card it has visible fields for, and is then sent those parts only. The
//! card stays bound to the page: every document around such a frame has the card's own origin.

use super::*;
use crate::direct_cdp::oopif::{CardGateway, card_gateways};

/// A part's key in the fill script's arguments, and its name in the answer.
const PARTS: [(&str, &str); 5] = [
    ("number", "number"),
    ("expiryMonth", "expMonth"),
    ("expiryYear", "expYear"),
    ("cvc", "cvc"),
    ("name", "name"),
];

pub(super) struct GatewayFill {
    pub(super) gateway: CardGateway,
    pub(super) values: FillValues,
}

/// Moves the parts that gateway frames ask for out of values. The second answer: a gateway frame was left out,
/// because a document around it is not the card's.
pub(super) async fn take_parts(
    handle: &TabHandle,
    values: &mut FillValues,
) -> (Vec<GatewayFill>, bool) {
    let card_origin = values.args["origin"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (gateways, left_out) = card_gateways(handle, &card_origin).await;
    let mut fills = Vec::new();
    for gateway in gateways {
        let ancestors = vec![card_origin.as_str(); gateway.depth];
        let mut args =
            json!({"kind": "card", "origin": gateway.origin, "ancestors": ancestors, "seen": true});
        let mut probe = args.clone();
        probe["probe"] = json!(true);
        for (key, _) in PARTS {
            if values.args[key].is_string() {
                probe[key] = json!("");
            }
        }
        let Ok(answer) = gateway.on.call_world(&PROVEN_FILL_FN, &[probe]).await else {
            continue;
        };
        let asked = answer["filledFields"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for (key, name) in PARTS {
            if asked.iter().any(|field| field == name) {
                args[key] = values.args[key].take();
            }
        }
        if !asked.is_empty() {
            let values = FillValues {
                args,
                secrets: Vec::new(),
            };
            fills.push(GatewayFill { gateway, values });
        }
    }
    (fills, left_out)
}

pub(super) fn has_parts(values: &FillValues) -> bool {
    PARTS.iter().any(|(key, _)| values.args[*key].is_string())
}

/// One answer for the page and its gateway frames.
pub(super) fn joined(answers: &[Value]) -> Value {
    let typed = |name: &&str| {
        let mut fields = answers
            .iter()
            .filter_map(|a| a["filledFields"].as_array())
            .flatten();
        fields.any(|field| field == *name)
    };
    let filled: Vec<&str> = PARTS.iter().map(|(_, name)| *name).filter(typed).collect();
    let delivery = match filled.len() {
        0 => "none",
        n if n == PARTS.len() => "complete",
        _ => "partial",
    };
    json!({"delivery": delivery, "filledFields": filled})
}
