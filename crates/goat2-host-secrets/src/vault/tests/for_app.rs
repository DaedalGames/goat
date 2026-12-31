use super::*;
use crate::vault::{AppUse, AppValueError};

const SITE: &str = "https://api.example";

/// Which entries an app gets, and for what. The rule, the kind and the sites come from the sealed record.
#[test]
fn an_app_gets_only_what_fits_its_use() {
    use AppValueError::*;
    let place = Place::new();
    let plain = place.vault.create(secret("PLAIN", None)).unwrap();
    let bound = place
        .vault
        .create(secret("BOUND", Some("api.example")))
        .unwrap();
    let key = |name: &str, access: VaultAgentAccessPolicy| {
        let mut key = api_key(name, "api.example");
        key.access = access;
        let VaultPayload::ApiKey(payload) = &mut key.payload else {
            unreachable!()
        };
        payload.allowed_hosts = vec!["files.example".into()];
        place.save(key).unwrap()
    };
    let auto = key("AUTO", VaultAgentAccessPolicy::AutoUse);
    let ask = key("ASK", VaultAgentAccessPolicy::AskEveryTime);
    let once = key("ONCE", VaultAgentAccessPolicy::AlwaysAskOnce);
    let never = key("NEVER", VaultAgentAccessPolicy::NeverShare);
    let shop = place
        .save(login("Shop", Some(SITE), "canary-user"))
        .unwrap();
    let paid = place.save(card("Visa")).unwrap();

    let (site, other) = (
        AppUse::Bearer(Some(SITE)),
        AppUse::Bearer(Some("https://b.example")),
    );
    let files = AppUse::Bearer(Some("https://files.example"));
    let here = AppUse::Bearer(Some("http://127.0.0.1:4000"));
    let (program, signature) = (AppUse::Program, AppUse::Signature);
    for (entry, usage, refused) in [
        (&plain.id, other, None),
        (&plain.id, here, None),
        (&plain.id, program, None),
        (&plain.name, signature, None),
        (&bound.id, site, None),
        (&bound.id, AppUse::Bearer(None), None),
        (&bound.id, other, Some(OtherSite)),
        (&bound.id, here, Some(OtherSite)),
        (&bound.id, program, Some(OtherSite)),
        (&bound.id, signature, None),
        (&auto.name, site, None),
        (&auto.id, files, None),
        (&auto.id, other, Some(OtherSite)),
        (&ask.id, site, Some(NeedsApproval)),
        (&once.id, signature, Some(NeedsApproval)),
        (&never.id, site, Some(NeverShared)),
        (&shop.id, site, Some(OtherKind)),
        (&paid.id, signature, Some(OtherKind)),
        (&"missing".to_owned(), signature, Some(NotFound)),
    ] {
        let resolved = place.vault.resolve_for_app(entry, usage);
        assert_eq!(resolved.err(), refused, "{entry} {usage:?}");
    }
    // The list says otherwise, as after an edit by hand. The sealed rule counts.
    place.edit_list(|list| {
        for entry in list["entries"].as_array_mut().unwrap() {
            entry["vault"]["agentAccess"] = serde_json::json!("auto_use");
        }
    });
    let edited = place.vault.resolve_for_app(&never.id, site);
    assert_eq!(edited.err(), Some(NeverShared));
}

/// A value that could not be kept out of an answer, or not be sent, is refused in words that do not hold it.
#[test]
fn an_app_gets_no_value_that_does_not_fit() {
    let place = Place::new();
    let vault = &place.vault;
    let entry = vault.create(secret("KEY", None)).unwrap().id;
    let by_name = vault.resolve_for_app("key", AppUse::Program).ok().unwrap();
    assert_eq!(
        (by_name.entry, by_name.value.as_str()),
        (entry.clone(), CANARY_INITIAL)
    );
    for (value, usage, fits) in [
        (" spaced-out ", AppUse::Signature, true),
        ("spaced out", AppUse::Bearer(None), false),
        ("nul\0inside", AppUse::Program, false),
        ("seven77", AppUse::Signature, false),
    ] {
        vault.rotate(&entry, value.into()).unwrap();
        let resolved = vault.resolve_for_app(&entry, usage);
        let text = resolved.as_ref().map(|v| v.value.as_str().to_owned()).ok();
        assert_eq!(text, fits.then(|| value.trim().to_owned()), "{value:?}");
        if let Err(error) = resolved {
            assert_eq!(error.code(), "secret_unusable");
            assert!(!format!("{error} {error:?}").contains(value.trim()));
        }
    }
    vault.revoke(&entry).unwrap();
    let gone = vault.resolve_for_app(&entry, AppUse::Signature).err();
    assert_eq!(gone, Some(AppValueError::NotFound));
}
