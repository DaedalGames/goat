//! Card fields inside payment gateway frames. An agent never sees these frames: a card fill finds them itself. Each one
//! is asked, without any value, which parts of a card it has visible fields for, and is then sent those parts only. The
//! card stays bound to the page: every document around such a frame has the card's own origin.

use super::*;
use crate::direct_cdp::oopif::{CardGateway, card_gateways};
use futures_util::future::join_all;
use std::time::Duration;
use tokio::time::timeout;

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

/// How long the frames may take to say which parts they ask for.
const ASK_BUDGET: Duration = Duration::from_secs(1);

/// Moves the parts that gateway frames ask for out of values. The second answer: a gateway frame was left out,
/// because a document around it is not the card's. All parts go to one gateway, and two that both show a field
/// for the number are refused: only the person knows which one is meant.
pub(super) async fn take_parts(
    handle: &TabHandle,
    values: &mut FillValues,
) -> Result<(Vec<GatewayFill>, bool), Value> {
    let card_origin = values.args["origin"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (gateways, left_out) = card_gateways(handle, &card_origin).await;
    let args_for = |gateway: &CardGateway| {
        let ancestors = vec![card_origin.as_str(); gateway.depth];
        json!({"kind": "card", "origin": gateway.origin, "ancestors": ancestors, "seen": true})
    };
    let asking = gateways.into_iter().map(|gateway| async {
        let mut probe = args_for(&gateway);
        probe["probe"] = json!(true);
        for (key, _) in PARTS {
            probe[key] = json!("");
        }
        let answer = timeout(ASK_BUDGET, gateway.on.call_world(&PROVEN_FILL_FN, &[probe])).await;
        let answer = answer.ok()?.ok()?;
        let asked = answer["filledFields"]
            .as_array()
            .filter(|asked| !asked.is_empty())?;
        Some((gateway, asked.clone()))
    });
    let asked: Vec<_> = join_all(asking).await.into_iter().flatten().collect();
    let mut for_number = asked
        .iter()
        .filter(|(_, asked)| asked.contains(&json!("number")));
    let first = for_number.next();
    if for_number.any(|(gateway, _)| first.is_some_and(|(f, _)| f.origin != gateway.origin)) {
        return Err(refused("params_not_allowed"));
    }
    let Some(chosen) = first
        .or(asked.first())
        .map(|(gateway, _)| gateway.origin.clone())
    else {
        return Ok((Vec::new(), left_out));
    };
    let mut fills = Vec::new();
    for (gateway, asked) in asked
        .into_iter()
        .filter(|(gateway, _)| gateway.origin == chosen)
    {
        let mut args = args_for(&gateway);
        for (key, name) in PARTS {
            if asked.iter().any(|field| field == name) {
                args[key] = values.args[key].take();
            }
        }
        let values = FillValues {
            args,
            secrets: Vec::new(),
        };
        fills.push(GatewayFill { gateway, values });
    }
    values.args["rest"] = json!(true);
    Ok((fills, left_out))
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
