//! fill_card in a real browser: the payment card goes into the payment fields and never into the gift card, loyalty or
//! voucher fields of the same checkout. The full table of field names is in browser-core's fillCard.test.ts.

use super::ops_fill_tests::{
    assert_fenced, assert_refused, evaluate, filled, in_child_frame, secure_site, site, typed_until,
};
use super::test_support::*;
use serde_json::{Value, json};
use std::sync::Arc;

const NUMBER: &str = "4111111111111111";

/// A checkout that asks for a gift card and a loyalty card before the payment card, which has no autocomplete hints.
const MIXED: &str = r##"<form id="gift-card-order">
<input name="giftCardNumber" autocomplete="cc-number"><input id="gift-card-security-code">
<input aria-label="Loyalty card number"><input placeholder="Voucher code" name="card_number">
<input name="cardNumber"><input name="expiry" placeholder="MM / YY"><input name="securityCode"><input name="cardholder"></form>"##;
/// One field for either kind of card, in an order whose own id says gift.
const EITHER: &str = r##"<form><input id="gift-order-1842-card-number" name="giftCardNumber" aria-label="Credit or gift card number">
<input autocomplete="cc-exp"><input id="gift-card-order-cvv"></form>"##;
/// Only a gift card is asked for.
const GIFT: &str = r##"<form><input id="eGiftCardNumber" autocomplete="cc-number"><input name="giftCardCvv" autocomplete="cc-csc"></form>"##;

/// The form with a script that tells the server, once, what the fields hold when the fill is done.
fn page(form: &str) -> String {
    format!(
        r##"<!doctype html>{form}<script>
document.addEventListener("input", () => queueMicrotask(() =>
  fetch("/got?" + [...document.querySelectorAll("input")].map((el) => encodeURIComponent(el.value)).join("|"))), {{ once: true }});
</script>"##
    )
}

fn card(tab: &Value, origin: &str) -> Value {
    json!({"op": "fill_card", "tabRef": tab, "origin": origin, "number": NUMBER,
        "expiryMonth": "7", "expiryYear": "2031", "cvc": "839", "name": "Jun Kim"})
}

#[tokio::test]
async fn a_payment_card_never_goes_into_gift_loyalty_or_voucher_fields() {
    let Some(port) = port_or_skip() else { return };
    let server = Server::start(Arc::new(|path: &str| {
        let form = match path {
            "/mixed" => MIXED,
            "/either" => EITHER,
            "/gift" => GIFT,
            _ => "",
        };
        ("text/html".to_owned(), Vec::new(), page(form))
    }))
    .await;
    let origin = server.url("");
    let fill = async |path: &str| {
        let tab = open(&port, &server.url(path)).await;
        let (_, value) = ok_parts(send(&port, card(&tab, &origin)).await);
        (value.unwrap(), tab)
    };

    let (gift, tab) = fill("/gift").await;
    assert_eq!(gift["filled"], Value::Bool(false), "{gift}");
    assert_eq!(gift["filledFields"], json!([]));
    // Nothing was typed, so the page stays readable, and its fields are empty.
    let held = "[...document.querySelectorAll('input')].map((el) => el.value.length)";
    assert_eq!(evaluate(&port, &tab, held).await, Ok(json!([0, 0])));
    ok_parts(send(&port, json!({"op": "close", "tabRef": tab})).await);

    let (mixed, _) = fill("/mixed").await;
    assert_eq!(mixed["delivery"], "complete", "{mixed}");
    let all = format!("||||{NUMBER}|07%2F31|839|Jun%20Kim");
    assert_eq!(typed_until(&server, 1).await, [all], "{mixed}");
    let (either, _) = fill("/either").await;
    assert_eq!(
        either["filledFields"],
        json!(["number", "expMonth", "expYear", "cvc"])
    );
    let some = format!("{NUMBER}|07%2F31|839");
    assert_eq!(typed_until(&server, 2).await[1], some);
    port.shutdown().await;
}

/// A gateway's page: one frame for the number, one for the rest, with a hidden number field a person never sees. A frame
/// with a query tells its own name instead of its field's.
const GATEWAY: &str = r##"<script>document.write(location.pathname === "/number" ? '<input id="num" autocomplete="cc-number">'
  : '<input id="exp" autocomplete="cc-exp"><input id="cvc" autocomplete="cc-csc"><input id="trap" autocomplete="cc-number" style="display:none">');
for (const el of document.querySelectorAll("input")) { el.id = location.search.slice(1) || el.id; track(el); }</script>"##;

/// Gateway frames at these addresses, each in a box with this style.
fn frames(boxes: &[(&str, &str)]) -> String {
    let one = |(style, at): &(&str, &str)| {
        format!(
            r##"<div style="{style}"><iframe src="https://{at}" style="width:400px;height:90px"></iframe></div>"##
        )
    };
    boxes.iter().map(one).collect()
}

#[tokio::test]
async fn a_gateway_frame_gets_only_the_parts_it_shows_and_only_on_the_cards_own_page() {
    let Some(port) = port_or_skip() else { return };
    let (log, _, _) = site(None).await;
    let (number, rest) = ("pay.gateway.localhost/number", "pay.gateway.localhost/rest");
    let other = "eu.pay.gateway.localhost/number?other";
    let (gateways, members) = (frames(&[("", number), ("", rest)]), "ads.shop.localhost");
    let checkout = |frames: &str| {
        format!(
            r##"<input id="holder" autocomplete="cc-name"><script>track(holder)</script>{frames}"##
        )
    };
    let shop = async |body: &str| {
        let page = format!(r##"<input aria-label="Member email">{body}"##);
        let hosts = [
            ("www.shop.localhost", &*page),
            (members, &gateways),
            ("pay.gateway.localhost", GATEWAY),
            ("eu.pay.gateway.localhost", GATEWAY),
        ];
        secure_site(&port, &log, &hosts).await
    };
    let fill = |tab: &Value| card(tab, "https://www.shop.localhost");

    // A frame nobody can see comes first and gets nothing.
    for hidden in ["opacity:0", "height:0;overflow:hidden"] {
        let before = typed_until(&log, 0).await.len();
        let tab = shop(&checkout(&frames(&[
            (hidden, other),
            ("", number),
            ("", rest),
        ])))
        .await;
        let (_, seen) = ok_parts(send(&port, json!({"op": "observe", "tabRef": tab})).await);
        let seen = seen.unwrap();
        let mut elements = seen["elements"].as_array().unwrap().iter();
        assert!(!elements.any(in_child_frame), "{seen}");
        let all = json!(["complete", ["number", "expMonth", "expYear", "cvc", "name"]]);
        assert_eq!(filled(&port, fill(&tab)).await, all);
        let mut got = typed_until(&log, before + 4).await.split_off(before);
        got.sort();
        let num = format!("num={NUMBER}");
        assert_eq!(got, ["cvc=839", "exp=07%2F31", "holder=Jun%20Kim", &num]);
        assert_fenced(&port, &tab).await;
    }

    // Without the number's own frame the number goes nowhere, least of all into the field nobody can see.
    let tab = shop(&checkout(&frames(&[("", rest)]))).await;
    let partial = json!(["partial", ["expMonth", "expYear", "cvc", "name"]]);
    assert_eq!(filled(&port, fill(&tab)).await, partial);
    let got = typed_until(&log, 11).await;
    assert!(
        got[8..].iter().all(|field| !field.contains(NUMBER)),
        "{got:?}"
    );

    // Two gateways that both show a number field, and a gateway inside a frame of another host.
    let tab = shop(&checkout(&frames(&[("", number), ("", other)]))).await;
    assert_refused(&port, fill(&tab), "params_not_allowed").await;
    let nested =
        format!(r##"<iframe src="https://{members}/" style="width:500px;height:400px"></iframe>"##);
    let tab = shop(&nested).await;
    assert_refused(&port, fill(&tab), "top_origin_mismatch").await;
    assert_eq!(typed_until(&log, 11).await.len(), 11);
    port.shutdown().await;
}
