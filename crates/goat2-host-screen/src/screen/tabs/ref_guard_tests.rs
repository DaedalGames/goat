use super::super::TabMethod;
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// How many requests of one kind reached the desktop.
macro_rules! sent {
    ($tab:expr, $kind:ident) => {{
        let requests = $tab.agent.requests();
        let sent = requests
            .iter()
            .filter(|r| matches!(r.2, ScreenTabRequest::$kind { .. }));
        sent.count()
    }};
}

struct OpenTab {
    relay: Arc<TabRelay>,
    agent: FakeDesktop,
    target: Value,
    bindings: std::sync::Mutex<crate::screen::child::Bindings>,
}

impl OpenTab {
    async fn on(
        answer: impl Fn(&ScreenTabRequest) -> Option<ScreenTabOutcome> + Send + Sync + 'static,
    ) -> Self {
        let relay = relay();
        let agent = FakeDesktop::attach(&relay, answer);
        let (target, bindings) = open_tab_directly(&relay, 65_536).await;
        Self {
            relay,
            agent,
            target,
            bindings,
        }
    }

    async fn reply(&self, method: TabMethod, mut args: Value) -> super::super::TabCallReply<'_> {
        args["targetRef"] = self.target.clone();
        super::super::call_with_delivery(
            Some(&*self.relay),
            &direct_ctx(65_536),
            method,
            &json!({"targetRef": self.target, "args": [args]}),
            &self.bindings,
            &std::sync::Mutex::new(Vec::new()),
            super::super::TabClipboardPaste::NotPaste,
        )
        .await
    }

    async fn call(&self, method: TabMethod, args: Value) -> Value {
        let reply = self.reply(method, args).await;
        if let Some(mutation) = reply.mutation {
            mutation.delivered();
        }
        reply.body
    }

    async fn click(&self) -> Value {
        self.call(TabMethod::Click, json!({"selector": "button"}))
            .await
    }

    async fn submit(&self) -> Value {
        self.call(TabMethod::PressKey, json!({"key": "Enter"}))
            .await
    }

    async fn observe(&self) -> Value {
        let seen = self.call(TabMethod::Observe, json!({})).await;
        assert!(seen["result"].is_object(), "{seen}");
        seen["result"]["v"].clone()
    }

    /// A failed pipe write and a cancelled write both drop the prepared reply.
    async fn drop_reply(&self, method: TabMethod, args: Value) {
        let reply = self.reply(method, args).await;
        assert!(reply.body["result"].is_object(), "{}", reply.body);
    }
}

#[tokio::test]
async fn observation_generations_advance_and_old_refs_never_dispatch() {
    let tab = OpenTab::on(desktop).await;
    let (first, second) = (tab.observe().await, tab.observe().await);
    let (old, new) = (&first["elements"][0]["ref"], &second["elements"][0]["ref"]);
    assert!(new["generation"].as_u64() > old["generation"].as_u64() && old["generation"].is_u64());
    let stale = tab.call(TabMethod::Click, json!({"ref": old})).await;
    assert_eq!(stale["error"]["code"], "stale_ref", "{stale}");
    assert_eq!(stale["error"]["effectStarted"], false);
    assert!(tab.call(TabMethod::Click, json!({"ref": new})).await["result"].is_object());
    assert_eq!(sent!(tab, Click), 1);
}

/// A page from rows of "id%frame@y role:state name", all but id and role optional. A ~ stands for 70 rows of text.
fn page_of(rows: &str) -> Value {
    let row = |(at, row): (usize, &str)| {
        let mut words = row.trim().splitn(3, ' ');
        let (place, role) = (words.next().unwrap(), words.next().unwrap());
        let (place, y) = place.split_once('@').unwrap_or((place, ""));
        let (id, frame) = place.split_once('%').unwrap_or((place, "f"));
        let (role, state) = role.split_once(':').unwrap_or((role, "pointer"));
        let y = y.parse().unwrap_or(at * 20);
        json!({"frameId": frame, "backendNodeId": id.parse::<u64>().unwrap(), "role": role, "name": words.next(),
            "states": [state],
            "bounds": {"x": 0, "y": y, "width": 200, "height": 100}})
    };
    let mut shown = page();
    shown["elements"] = rows
        .replace('~', &"| 6 text x ".repeat(70))
        .split('|')
        .enumerate()
        .map(row)
        .collect();
    shown
}

/// Each line is a case, what replaces what between the observation and the click of element 9, and the page. The ref
/// holds in those with a plus.
const CASES: &str = "
+a clock beside it; :01 -> :02; 1 text Time 12:00:01 | 9 button Save
+a countdown; :02 -> :01; 1 dialog Signed out in 00:09:02 | 9 button Stay
+a clock over a list; :01 -> :02; 1 text 12:00:01 | 2 text Ann | 3 button Drop | 4 text Bob | 9 button Drop
+far away; Old -> New; 9 button Save ~ | 8 text Old
+another row; Di -> Zoe; 1 text Ann | 2 button Drop | 3 text Bob | 9 button Drop | 4 text Cy | 5 button Drop | 7 text Di | 8 button Drop
+a scroll under a fixed header; @1 -> @5; 1@0 text Top | 2@100 heading Home | 3@120 text Hello | 9@140 button Save
+its own turn; disabled -> focused; 2 heading Home | 9 button:disabled Save
the control itself; Save -> Send; 1 text Home | 9 button Save
a new element in its place; 9 -> 7; 1 text Home | 9 button Save
switched off; button -> button:disabled; 1 text Home | 9 button Save
a recycled row; Bob -> Dan; 1 text Ann | 2 button Drop | 3 text Bob | 9 button Drop | 4 text Cy | 5 button Drop
an alarm that looks like a clock; 15:22 -> 17:40; 1 text Door forced 09:15:22 | 9 button Seen
a name above the last heading; Ann -> Bob; 1 heading Order | 2 text For Ann | 3 heading Actions | 9 button Refund
a name below it; Ann -> Bob; 9 button Refund | 1 heading Order | 2 text For Ann
the day above a list; Mon -> Tue; 1 heading Mon | 2 text 09 | 3 button Book | 4 text 10 | 9 button Book
the day as plain text; Mon -> Tue; 1 text Mon | 2 text 09 | 3 button Book | 4 text 10 | 9 button Book
an order whose rows go on after the button; 41 -> 42; 1 text Order 41 | 2 text Hat | 3 button Refund | 4 text Sent | 5 text Shoe | 9 button Refund | 7 text Packed
the day between two lists; Tue -> Wed; 1 heading Mon | 2 text 09 | 3 button Book | 4 heading Tue | 5 text 09 | 6 button Book | 7 text 10 | 9 button Book
buttons in their own column; Bob -> Dan; 1 text Ann | 2 text Bob | 3 button Drop | 9 button Drop
equal rows; Old -> New; 1 text Ann | 2 button Drop | 3 text Ann | 9 button Drop ~ | 8 text Old
a frame; 41 -> 42; 1 text Queue | 9 button Approve ~ | 8%g text Invoice 41
another selected row; option Bob -> option:selected Bob; 9 button Drop ~ | 1 option Ann | 2 option Bob
a tick; :pointer -> :checked; 9 button Drop ~ | 8 checkbox:pointer Bob
a shared toolbar; 9@0 -> 9@100; 1@0 text Ann | 2@100 text Bob | 3@200 text Cy | 9@0 button Drop
a shared toolbar with a twin; 9@100 -> 9@200; 1@0 button Drop | 2@100 text Ann | 3@200 text Bob | 9@100 button Drop
an open menu elsewhere; :pointer More -> :expanded More; 9 button Drop ~ | 8 button:pointer More
withheld words; Tip 1 -> Tip 2; 1 text [REDACTED] | 9 button Drop ~ | 8 text Tip 1
interactiveOnly; :01 -> :02; 1 text 12:00:01 | 9 button Save
query; :01 -> :02; 1 text 12:00:01 | 9 button Save
scope; :01 -> :02; 1 text 12:00:01 | 9 button Save
url; Old -> New; 9 button Save ~ | 8 text Old
surfaceGeneration; Old -> New; 9 button Save ~ | 8 text Old";

#[tokio::test]
async fn a_ref_holds_until_it_would_act_on_something_else() {
    for line in CASES.lines().skip(1) {
        let (code, clicks) = match line.starts_with('+') {
            true => (Value::Null, 1),
            false => (json!("stale_ref"), 0),
        };
        let mut parts = line.splitn(3, "; ");
        let [case, change, rows] = std::array::from_fn(|_| parts.next().unwrap());
        let (from, to) = change.split_once(" -> ").unwrap();
        let (before, mut after) = (page_of(rows), page_of(&rows.replace(from, to)));
        if after[case].is_string() || after[case].is_u64() {
            after[case] = json!("another");
        }
        assert_ne!(before, after, "{case}");
        let first = AtomicBool::new(true);
        let tab = OpenTab::on(move |r| match r {
            ScreenTabRequest::Observe { .. } => {
                let is_first = first.swap(false, Ordering::SeqCst);
                let mut shown = if is_first {
                    before.clone()
                } else {
                    after.clone()
                };
                shown["domGeneration"] = json!(u8::from(is_first));
                Some(ok(Some(shown)))
            }
            _ => desktop(r),
        })
        .await;
        let read = match case {
            "interactiveOnly" => json!({"interactiveOnly": true}),
            "query" => json!({"query": {"text": "Save"}}),
            "scope" => json!({"scope": "#row"}),
            _ => json!({}),
        };
        let seen = tab.call(TabMethod::Observe, read).await;
        let mut rows = seen["result"]["v"]["elements"].as_array().unwrap().iter();
        let nine = rows.find(|row| row["ref"]["backendNodeId"] == 9).unwrap();
        let clicked = tab
            .call(TabMethod::Click, json!({"ref": nine["ref"]}))
            .await;
        assert_eq!(
            (&clicked["error"]["code"], sent!(tab, Click)),
            (&code, clicks),
            "{case}"
        );
    }
}

fn unknown(reason: &str) -> Option<ScreenTabOutcome> {
    let reason = serde_json::from_value(json!(reason)).unwrap();
    Some(ScreenTabOutcome::Unknown { reason })
}

#[tokio::test]
async fn a_timed_out_mutation_requires_an_observation_before_retry() {
    let tab = OpenTab::on(|r| match r {
        ScreenTabRequest::Click { .. } => unknown("timed_out"),
        _ => desktop(r),
    })
    .await;
    assert_eq!(tab.click().await["error"]["code"], "unknown_outcome");
    assert_eq!(tab.click().await["error"]["code"], "observation_required");
    assert_eq!(sent!(tab, Click), 1);
    tab.observe().await;
    assert_eq!(tab.click().await["error"]["code"], "unknown_outcome");
}

#[tokio::test]
async fn every_unconfirmed_mutation_requires_observation_including_an_oversized_reply() {
    for reason in [
        "evaluation_failed",
        "redaction_refused",
        "redaction_history_lost",
        "reply_too_large",
    ] {
        let tab = OpenTab::on(move |r| match r {
            ScreenTabRequest::Evaluate { .. } if reason == "reply_too_large" => {
                Some(ok(Some(json!({"result":"a".repeat(70_000)}))))
            }
            ScreenTabRequest::Evaluate { .. } => unknown(reason),
            _ => desktop(r),
        })
        .await;
        let evaluate = || tab.call(TabMethod::Evaluate, json!({"expression":"window.save()"}));
        let failed = evaluate().await;
        assert_eq!(failed["error"]["code"], reason, "{failed}");
        assert_eq!(
            evaluate().await["error"]["code"],
            "observation_required",
            "{reason}"
        );
        assert_eq!(sent!(tab, Evaluate), 1);
    }
}

#[tokio::test]
async fn reselecting_a_tab_in_a_later_turn_does_not_authorize_a_retry() {
    let relay = relay();
    let agent = FakeDesktop::attach(&relay, |r| match r {
        ScreenTabRequest::Click { .. } => unknown("lost_channel"),
        _ => desktop(r),
    });
    let s = supervisor(&relay, None);
    let click = "const tab = await screen.tab('tab-2'); try { await tab.click('button'); } catch(e) { return e.code; }";
    for (turn, code) in [("one", "unknown_outcome"), ("two", "observation_required")] {
        let clicked = cell(&s, turn, turn, click).await;
        assert_eq!(clicked.frame["value"], code, "{}", clicked.frame);
    }
    let clicks = agent
        .requests()
        .iter()
        .filter(|r| matches!(r.2, ScreenTabRequest::Click { .. }))
        .count();
    assert_eq!(clicks, 1);
}

#[tokio::test]
async fn cancelling_a_dispatched_click_requires_observation_before_another_effect() {
    let sent = Arc::new(tokio::sync::Notify::new());
    let arrived = sent.clone();
    let tab = OpenTab::on(move |request| match request {
        ScreenTabRequest::Click { .. } => {
            arrived.notify_one();
            None
        }
        _ => desktop(request),
    })
    .await;
    // The relay has admitted this click. Drop its future as an emergency stop
    // would, before the desktop confirms whether the page received it.
    tokio::select! {
        () = sent.notified() => {}
        reply = tab.click() => panic!("unexpected reply: {reply}"),
    }
    assert_eq!(tab.submit().await["error"]["code"], "observation_required");
    assert_eq!(sent!(tab, PressKey), 0);
    tab.observe().await;
    assert!(tab.submit().await["result"].is_object());
}

#[tokio::test]
async fn undelivered_action_and_observation_replies_cannot_authorize_retries() {
    let click = json!({"selector": "button"});
    let batch =
        json!({"steps": [{"method": "click", "args": click}, {"method": "observe", "args": {}}]});
    for (method, args) in [(TabMethod::Click, click), (TabMethod::Batch, batch)] {
        let tab = OpenTab::on(desktop).await;
        tab.drop_reply(method, args).await;
        assert!(sent!(tab, Click) > 0);
        assert_eq!(
            tab.submit().await["error"]["code"],
            "observation_required",
            "{method:?}"
        );
        tab.drop_reply(TabMethod::Observe, json!({})).await;
        assert_eq!(tab.submit().await["error"]["code"], "observation_required");
        tab.observe().await;
        assert!(tab.submit().await["result"].is_object());
    }
}
