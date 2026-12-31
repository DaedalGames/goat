use goat2_contracts::SecretScope;

use super::super::items::{ApiKeyPayload, LoginPayload, PaymentCardPayload, VaultItem};
use super::super::*;
use super::AppValueError::*;
use super::*;

const VALUE: &str = "canary-of-one-app";
const SITE: &str = "https://api.example";

struct Place {
    dir: tempfile::TempDir,
    vault: ManagedSecretsVault,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let key = VaultBackend::EnvKey(HostSecret::new([5; 32]));
        let vault = ManagedSecretsVault::open_with_backend(dir.path(), crate::system_clock(), key);
        let vault = vault.unwrap();
        Self { dir, vault }
    }

    fn plain(&self, name: &str, domain: Option<&str>) -> String {
        let entry = CreateManagedSecretInput {
            name: name.into(),
            scope: SecretScope::Global,
            domain: domain.map(Into::into),
            description: None,
            value: VALUE.into(),
        };
        self.vault.create(entry).unwrap().id
    }

    fn item(&self, name: &str, access: VaultAgentAccessPolicy, payload: VaultPayload) -> String {
        let item = VaultItem {
            name: name.into(),
            domain: Some("api.example".into()),
            access,
            payload,
        };
        let saved = self.vault.create_item(SecretScope::Global, None, item);
        saved.unwrap().id
    }
}

/// Which entries an app gets, and for what. The rule, the kind and the sites come from the sealed record.
#[test]
fn an_app_gets_only_what_fits_its_use() {
    use VaultAgentAccessPolicy::{AlwaysAskOnce, AskEveryTime, AutoUse, NeverShare};
    let place = Place::new();
    let plain = place.plain("PLAIN", None);
    let bound = place.plain("BOUND", Some("api.example"));
    let key = |name: &str, access| {
        let key = ApiKeyPayload {
            value: VALUE.into(),
            allowed_hosts: vec!["files.example".into()],
        };
        place.item(name, access, VaultPayload::ApiKey(key))
    };
    let auto = key("AUTO", AutoUse);
    let (ask, once) = (key("ASK", AskEveryTime), key("ONCE", AlwaysAskOnce));
    let never = key("NEVER", NeverShare);
    let login = LoginPayload {
        username: "ann".into(),
        password: VALUE.into(),
        totp: None,
        previous_passwords: Vec::new(),
    };
    let login = place.item("Shop", AutoUse, VaultPayload::Login(login));
    let card = PaymentCardPayload::new("4242 4242 4242 4242", "7", "31", "A Person").unwrap();
    let card = place.item("Visa", AutoUse, VaultPayload::PaymentCard(card));

    let to = |origin| AppUse::Bearer(Some(origin));
    let (site, other) = (to(SITE), to("https://b.example"));
    let here = to("http://127.0.0.1:4000");
    let (program, signature) = (AppUse::Program, AppUse::Signature);
    for (entry, usage, refused) in [
        (plain.as_str(), other, None),
        (&plain, here, None),
        (&plain, program, None),
        ("plain", signature, None),
        (&bound, site, None),
        (&bound, AppUse::Bearer(None), None),
        (&bound, other, Some(OtherSite)),
        (&bound, here, Some(OtherSite)),
        (&bound, program, Some(OtherSite)),
        (&bound, signature, None),
        ("AUTO", site, None),
        (&auto, to("https://files.example"), None),
        (&auto, other, Some(OtherSite)),
        (&ask, site, Some(NeedsApproval)),
        (&once, signature, Some(NeedsApproval)),
        (&never, site, Some(NeverShared)),
        (&login, site, Some(OtherKind)),
        (&card, signature, Some(OtherKind)),
        ("missing", signature, Some(NotFound)),
    ] {
        let resolved = place.vault.resolve_for_app(entry, usage);
        assert_eq!(resolved.err(), refused, "{entry} {usage:?}");
    }

    // The list says otherwise, as after an edit by hand. The sealed rule and the sealed site count.
    let path = place.dir.path().join(INDEX_FILENAME);
    let list = fs::read_to_string(&path).unwrap();
    let edited = list.replace("never_share", "auto_use");
    let mut edited: serde_json::Value = serde_json::from_str(&edited).unwrap();
    let entries = edited["entries"].as_array_mut().unwrap().iter_mut();
    for entry in entries.filter(|entry| entry["id"] == bound) {
        entry["domain"] = "b.example".into();
    }
    assert_ne!(
        edited,
        serde_json::from_str::<serde_json::Value>(&list).unwrap()
    );
    fs::write(&path, edited.to_string()).unwrap();
    let resolve = |entry: &str, usage| place.vault.resolve_for_app(entry, usage).err();
    assert_eq!(resolve(&never, site), Some(NeverShared));
    assert!(matches!(resolve(&bound, other), Some(Vault(_))));
}

/// A value that could not be kept out of an answer, or not be sent, is refused in words that do not hold it.
#[test]
fn an_app_gets_no_value_that_does_not_fit() {
    let place = Place::new();
    let entry = place.plain("KEY", None);
    let by_name = place.vault.resolve_for_app("key", AppUse::Program);
    let by_name = by_name.ok().unwrap();
    assert_eq!(
        (by_name.entry.as_str(), by_name.value.as_str()),
        (entry.as_str(), VALUE)
    );
    for (value, usage, fits) in [
        (" spaced-out ", AppUse::Signature, true),
        ("spaced out", AppUse::Bearer(None), false),
        ("nul\0inside", AppUse::Program, false),
        ("seven77", AppUse::Signature, false),
    ] {
        place.vault.rotate(&entry, value.into()).unwrap();
        let resolved = place.vault.resolve_for_app(&entry, usage);
        let text = resolved.as_ref().map(|v| v.value.as_str().to_owned()).ok();
        assert_eq!(text, fits.then(|| value.trim().to_owned()), "{value:?}");
        if let Err(error) = resolved {
            assert_eq!(error.code(), "secret_unusable");
            assert!(!format!("{error} {error:?}").contains(value.trim()));
        }
    }
    place.vault.revoke(&entry).unwrap();
    let gone = place.vault.resolve_for_app(&entry, AppUse::Signature).err();
    assert_eq!(gone, Some(NotFound));
}
