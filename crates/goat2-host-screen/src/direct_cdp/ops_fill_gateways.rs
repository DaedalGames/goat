//! Card fields inside payment gateway frames. An agent never sees these frames: a card fill finds them itself. Each one
//! is asked, without any value, which parts of a card it has visible fields for, and is then sent those parts only. The
//! card stays bound to the page: every document around such a frame has the card's own origin.

use super::*;
use crate::direct_cdp::oopif::{CardGateway, CardGateways, card_gateways};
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
const ASK_BUDGET: Duration = Duration::from_secs(3);

/// Which of the frames gets the card, from what each one asks for (None: it did not answer). A frame that stays silent
/// could be the one the person means, and so could either of two that show a number field: nothing is typed then.
fn choose(asked: &[Option<Vec<String>>]) -> Result<Option<usize>, &'static str> {
    if asked.contains(&None) {
        return Err("expired");
    }
    let asks = |wanted: fn(&String) -> bool| {
        let frames = asked.iter().enumerate();
        frames
            .filter(move |(_, parts)| parts.iter().flatten().any(wanted))
            .map(|(at, _)| at)
    };
    let mut numbers = asks(|part| part == "number");
    let first = numbers.next();
    if numbers.next().is_some() {
        return Err("card_form_unclear");
    }
    Ok(first.or_else(|| asks(|_| true).next()))
}

/// Moves the parts that gateway frames ask for out of values. All of them go to one gateway. The second answer: a
/// gateway frame was left out, because the page around it or its origin is not the card's.
pub(super) async fn take_parts(
    handle: &TabHandle,
    values: &mut FillValues,
) -> Result<(Vec<GatewayFill>, bool), Value> {
    let card_origin = values.args["origin"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let CardGateways {
        shown,
        left_out,
        silent,
    } = card_gateways(handle, &card_origin).await;
    if silent {
        return Err(refused("expired"));
    }
    let args_for = |gateway: &CardGateway| {
        let ancestors = vec![card_origin.as_str(); gateway.depth];
        json!({"kind": "card", "origin": gateway.origin, "ancestors": ancestors, "seen": true})
    };
    let asking = shown.iter().map(|gateway| async {
        let mut probe = args_for(gateway);
        probe["probe"] = json!(true);
        for (key, _) in PARTS {
            probe[key] = json!("");
        }
        let answer = timeout(ASK_BUDGET, gateway.on.call_world(&PROVEN_FILL_FN, &[probe])).await;
        let answer = answer.ok()?.ok()?;
        Some(serde_json::from_value(answer["filledFields"].clone()).unwrap_or_default())
    });
    let asked = join_all(asking).await;
    let Some(chosen) = choose(&asked).map_err(refused)? else {
        return Ok((Vec::new(), left_out));
    };
    let origin = shown[chosen].origin.clone();
    let mut fills = Vec::new();
    for (gateway, asked) in shown.into_iter().zip(asked) {
        let asked = asked.unwrap_or_default();
        if gateway.origin != origin || asked.is_empty() {
            continue;
        }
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

#[cfg(test)]
mod tests {
    #[test]
    fn a_silent_frame_or_a_second_number_field_keeps_the_card_back() {
        let asks = |parts: &[&str]| Some(parts.iter().map(|part| (*part).to_owned()).collect());
        let choose = |frames: &[Option<Vec<String>>]| super::choose(frames);
        assert_eq!(
            choose(&[asks(&[]), asks(&["cvc"]), asks(&["number"])]),
            Ok(Some(2))
        );
        assert_eq!(choose(&[asks(&[]), asks(&["cvc"])]), Ok(Some(1)));
        assert_eq!(choose(&[asks(&[])]), Ok(None));
        assert_eq!(choose(&[asks(&["number"]), None]), Err("expired"));
        let twice = [asks(&["number"]), asks(&["number", "cvc"])];
        assert_eq!(choose(&twice), Err("card_form_unclear"));
    }
}
