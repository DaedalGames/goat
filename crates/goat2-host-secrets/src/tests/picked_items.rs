use super::*;

/// A person picks a saved login or card. It is used like typed text, and only on its site.
#[tokio::test]
async fn a_picked_login_or_card_fills_like_a_typed_one() {
    use crate::vault::items::{LoginPayload, PaymentCardPayload, VaultItem, VaultPayload};
    let dir = temp_dir();
    let open = {
        let dir = dir.path().join("secrets");
        move || {
            let key = crate::VaultBackend::EnvKey(goat2_contracts::HostSecret::new([5; 32]));
            crate::ManagedSecretsVault::open_with_backend(&dir, crate::system_clock(), key)
        }
    };
    let save = |payload| {
        let item = VaultItem {
            name: "Shop".into(),
            domain: Some(ORIGIN.into()),
            access: goat2_contracts::VaultAgentAccessPolicy::AlwaysAskOnce,
            payload,
        };
        let scope = goat2_contracts::SecretScope::Global;
        open().unwrap().create_item(scope, None, item).unwrap().id
    };
    let login_id = save(VaultPayload::Login(LoginPayload {
        username: "ann".into(),
        password: " pass word ".into(),
        totp: crate::authenticator::parse_setup_key(KEY),
        previous_passwords: Vec::new(),
    }));
    let card = PaymentCardPayload::new("4242424242424242", "7", "31", "A Person").unwrap();
    let card_id = save(VaultPayload::PaymentCard(card));
    let service = |kind| {
        let items = crate::SavedItems::with_vault(Arc::new(open.clone()), Arc::new(|_| true));
        let (store, ledger) = (
            Arc::new(MemoryStore::default()),
            Arc::new(FakeLedger::new(kind, Some(ORIGIN))),
        );
        let service = SecretRequests::new(store, ledger, None, Arc::new(|| START)).unwrap();
        service.with_saved_items(items)
    };
    let me = thread();

    let logins = service(SecretRequestKind::Login);
    let picked = SecretRequestAnswer::Reference {
        reference: SecretReference {
            provider: goat2_contracts::LOCAL_VAULT_PROVIDER.into(),
            reference: login_id,
        },
    };
    logins.answer(answer_input(picked)).await.unwrap();
    let secret_ref = logins.saved_ref(&me, &request_id()).unwrap();
    let elsewhere = target(&secret_ref, &me, "https://other.example");
    let refused = logins
        .use_login(elsewhere, |_| done(LoginDelivery::Complete))
        .await;
    assert!(refused.is_err());
    let filled = logins.use_login(target(&secret_ref, &me, ORIGIN), |login| {
        assert_eq!((&*login.username, &*login.password), ("ann", " pass word "));
        done(LoginDelivery::Complete)
    });
    assert_eq!(filled.await.unwrap(), LoginDelivery::Complete);
    // The item's codes come along.
    let code = logins.use_one_time_code(target(&secret_ref, &me, ORIGIN), |_| {
        done(LoginDelivery::Complete)
    });
    assert_eq!(code.await.unwrap(), LoginDelivery::Complete);

    let cards = service(SecretRequestKind::Card);
    let cvc = "x".into();
    let bad = SecretRequestAnswer::UseSavedCard {
        vault_item_id: card_id.clone(),
        cvc,
    };
    let refused = cards.answer(answer_input(bad)).await;
    assert_eq!(
        reason(refused),
        Reason::InvalidCard,
        "the same rules as for a typed card"
    );
    let cvc = "003".into();
    let picked = SecretRequestAnswer::UseSavedCard {
        vault_item_id: card_id,
        cvc,
    };
    cards.answer(answer_input(picked)).await.unwrap();
    let secret_ref = cards.saved_ref(&me, &request_id()).unwrap();
    let paid = cards.use_card(target(&secret_ref, &me, ORIGIN), |card| {
        assert_eq!((&*card.number, &*card.cvc), ("4242424242424242", "003"));
        done(LoginDelivery::Complete)
    });
    assert_eq!(paid.await.unwrap(), LoginDelivery::Complete);
}

#[tokio::test]
async fn a_pick_that_cannot_be_used_is_refused_and_nothing_is_stored() {
    let reference = |provider: &str| SecretRequestAnswer::Reference {
        reference: SecretReference {
            provider: provider.into(),
            reference: "sec_1".into(),
        },
    };
    let (vault_item_id, cvc) = ("sec_1".into(), "003".into());
    let card = SecretRequestAnswer::UseSavedCard { vault_item_id, cvc };
    let vault = goat2_contracts::LOCAL_VAULT_PROVIDER;
    use SecretRequestKind::{Card, Login, Secret};
    for (case, kind, answer, refusal) in [
        (
            "1Password for a login",
            Login,
            reference("one_password"),
            Reason::AnswerMismatch,
        ),
        (
            "login for a card",
            Card,
            reference(vault),
            Reason::AnswerMismatch,
        ),
        (
            "no Vault for a login",
            Login,
            reference(vault),
            Reason::ReferenceUnreadable,
        ),
        (
            "no Vault for a secret",
            Secret,
            reference(vault),
            Reason::ReferenceUnreadable,
        ),
        (
            "no Vault for a card",
            Card,
            card,
            Reason::ReferenceUnreadable,
        ),
    ] {
        let h = Harness::new(Options {
            kind: Some(kind),
            ..site_options()
        });
        assert_eq!(h.refusal(answer).await, Some(refusal), "{case}");
        assert!(
            h.store.values().is_empty() && h.recorded().is_empty(),
            "{case}"
        );
    }
}
