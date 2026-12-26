//! Redeeming an earned limit reset ([Providers::consume_reset_credit]) on the stand-in driver of the sign-in tests.

use goat2_engine_api::ConsumeResetCreditOutcome as Outcome;

use super::*;

/// personal is signed in, used up and has a reset, and the host knows that its quota is over.
async fn used_up() -> Fixture {
    let f = fixture(CODEX);
    *f.driver.used.lock().unwrap() = Some(100.0);
    f.signed_in("personal", ANA).await;
    let now = goat2_engine_api::now_ms();
    let signal =
        goat2_engine_api::AccountSignal::from_error(None, &["usageLimitExceeded"], None, now);
    let verdict = account_health::classify(CODEX, None, &signal.unwrap(), now).unwrap();
    let mut state = f.providers().state.lock().unwrap();
    state.health.record(CODEX, "personal", verdict, now);
    drop(state);
    assert!(!open(&f));
    f
}

fn open(f: &Fixture) -> bool {
    let own = f.providers().instance("personal").unwrap();
    let auth = f.row("personal").unwrap();
    let state = f.providers().state.lock().unwrap();
    let settings = f.settings.get();
    let health = f
        .providers()
        .health_in(&state, &settings, &own, &auth, None);
    health.status == goat2_contracts::AccountHealthStatus::Open
}

fn used(f: &Fixture) -> f64 {
    f.providers().latest_usage("personal").unwrap().windows[0].used_percent
}

async fn redeem(f: &Fixture, id: &str, key: &str) -> Result<Outcome, ProviderRefusal> {
    let credit = Some("credit-1".to_owned());
    f.providers()
        .consume_reset_credit(&f.host, id, credit, key.to_owned())
        .await
}

fn keys(f: &Fixture) -> Vec<String> {
    let redeemed = f.driver.redeemed.lock().unwrap();
    let keys = redeemed.iter().map(|(_, req)| req.idempotency_key.clone());
    keys.collect()
}

#[tokio::test]
async fn a_used_reset_opens_the_account_again_at_once() {
    for outcome in [Outcome::Reset, Outcome::AlreadyRedeemed] {
        let f = used_up().await;
        *f.driver.reset_answers.lock().unwrap() = vec![Ok(outcome)];
        assert_eq!(redeem(&f, "personal", "attempt").await, Ok(outcome));
        eventually("the limits are read again", || used(&f) == 0.0).await;
        assert!(open(&f), "{outcome:?}");
        let redeemed = f.driver.redeemed.lock().unwrap();
        let (id, req) = &redeemed[0];
        assert_eq!(id, "personal");
        assert_eq!(req.credit_id.as_deref(), Some("credit-1"));
        assert_eq!(req.idempotency_key, "attempt");
        assert_eq!(req.expected_account_id.as_deref(), Some(ANA));
    }
}

#[tokio::test]
async fn an_answer_that_changed_nothing_starts_no_check() {
    for outcome in [Outcome::NothingToReset, Outcome::NoCredit] {
        let f = used_up().await;
        let checks = f.driver.probes_of("personal");
        *f.driver.reset_answers.lock().unwrap() = vec![Ok(outcome)];
        assert_eq!(redeem(&f, "personal", "attempt").await, Ok(outcome));
        tokio::task::yield_now().await;
        assert_eq!(f.driver.probes_of("personal"), checks);
        assert!(!open(&f));
    }
}

/// The provider may have used the reset although its answer was lost, so the next try is the same attempt.
#[tokio::test]
async fn an_attempt_without_an_answer_keeps_its_key_until_it_has_one() {
    let f = used_up().await;
    let lost = Err(EngineError::Transport("no answer".into()));
    *f.driver.reset_answers.lock().unwrap() = vec![lost, Ok(Outcome::AlreadyRedeemed)];
    let error = redeem(&f, "personal", "first").await.unwrap_err();
    assert!(matches!(error, ProviderRefusal::Internal(_)), "{error:?}");
    assert_eq!(
        redeem(&f, "personal", "second").await,
        Ok(Outcome::AlreadyRedeemed)
    );
    redeem(&f, "personal", "third").await.unwrap();
    assert_eq!(keys(&f), ["first", "first", "third"]);
}

#[tokio::test]
async fn an_unknown_or_disabled_instance_reaches_no_driver() {
    let f = used_up().await;
    let error = redeem(&f, "nobody", "a").await.unwrap_err();
    assert!(matches!(error, ProviderRefusal::NotFound(_)), "{error:?}");
    f.instance("personal", |i| i.enabled = false);
    let error = redeem(&f, "personal", "b").await.unwrap_err();
    assert!(
        matches!(error, ProviderRefusal::NotAvailable(_)),
        "{error:?}"
    );
    assert!(keys(&f).is_empty());
}

#[tokio::test]
async fn a_refusal_is_told_apart_from_an_unsupported_provider() {
    let f = used_up().await;
    *f.driver.reset_answers.lock().unwrap() = vec![
        Err(EngineError::Unsupported("x".into())),
        Err(EngineError::NotAllowed(
            "Signed in to another account.".into(),
        )),
    ];
    let error = redeem(&f, "personal", "a").await.unwrap_err();
    assert!(
        matches!(error, ProviderRefusal::NotAvailable(_)),
        "{error:?}"
    );
    let error = redeem(&f, "personal", "b").await.unwrap_err();
    let refused = ProviderRefusal::NotAllowed("Signed in to another account.".into());
    assert_eq!(error, refused);
    assert_eq!(
        keys(&f),
        ["a", "b"],
        "nothing was sent, so each is a new attempt"
    );
}
