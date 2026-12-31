//! The Vault values an app is given: read when they are used, never while the Vault fence is on, and taken out of
//! everything the app answers.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use goat2_contracts::SecretPlaintext;
use goat2_contracts::goat_app::GoatAppSecretTarget;
use goat2_host_kit::settings::SettingsStore;
use goat2_host_secrets::secret_fetch::SecretScrubber;
use goat2_host_secrets::vault::{AppUse, AppValue, AppValueError};
use goat2_host_secrets::{ManagedSecretsVault, system_clock};
use goat2_host_store::apps::AppRecord;
use serde_json::Value;

use super::sidecar::Env;
use super::{invalid, refusal};
use crate::api::{ErrorCode, SurfaceError};

/// The Vault of this host, as far as apps get something from it. Every read may block.
pub struct AppVault {
    dir: PathBuf,
    pub(super) settings: Arc<SettingsStore>,
}

fn refused(error: AppValueError) -> Box<SurfaceError> {
    let code = match error {
        AppValueError::Vault(_) => ErrorCode::Unavailable,
        _ => ErrorCode::FailedPrecondition,
    };
    refusal(code, error.code(), &error.to_string())
}

impl AppVault {
    pub fn new(data_dir: &Path, settings: Arc<SettingsStore>) -> Self {
        Self {
            dir: data_dir.join("secrets"),
            settings,
        }
    }

    /// Whether the owner keeps the Vault closed. Settings that cannot be read may say so, too.
    pub(super) fn refuse_fenced(&self) -> Result<(), Box<SurfaceError>> {
        let is_unread = self.settings.unknown_mcp_servers().is_none();
        if !self.settings.get().vault_fence_enabled && !is_unread {
            return Ok(());
        }
        let message = "The Vault fence is on, so no app gets a secret.";
        Err(refusal(
            ErrorCode::FailedPrecondition,
            "vault_fenced",
            message,
        ))
    }

    /// The value of the Vault entry `key` for one use.
    pub(super) fn value(
        &self,
        key: &str,
        usage: AppUse<'_>,
    ) -> Result<AppValue, Box<SurfaceError>> {
        self.refuse_fenced()?;
        let vault = ManagedSecretsVault::open(&self.dir, system_clock());
        let vault = vault.map_err(|error| refused(error.into()))?;
        let value = vault.resolve_for_app(key, usage).map_err(refused)?;
        // The fence can come on while the Vault was read.
        self.refuse_fenced()?;
        Ok(value)
    }

    /// The id of the entry the owner names for `slot`, once an app may use it there. A window lists entries by their id.
    pub(super) fn entry(
        &self,
        app: &AppRecord,
        slot: &str,
        key: &str,
    ) -> Result<String, Box<SurfaceError>> {
        let origin = app.bridge().remote_mcp.and_then(|server| server.origin());
        let usage = match app.manifest.secret_target(slot) {
            Some(GoatAppSecretTarget::RemoteMcpBearer) => AppUse::Bearer(origin.as_deref()),
            Some(GoatAppSecretTarget::SidecarEnv) => AppUse::Program,
            Some(GoatAppSecretTarget::WebhookHmac) => AppUse::Signature,
            None => return Err(invalid("the app has no secret slot of this name")),
        };
        Ok(self.value(key, usage)?.entry)
    }

    /// The name of the entry with the id or name `key`, for a person to read.
    pub(super) fn label(&self, key: &str) -> Result<String, Box<SurfaceError>> {
        let vault = ManagedSecretsVault::open(&self.dir, system_clock());
        let entries = vault.and_then(|vault| vault.list());
        let entries = entries.map_err(|error| refused(error.into()))?;
        let entry = entries.into_iter().find(|entry| entry.id == key);
        Ok(entry.map_or_else(|| key.to_owned(), |entry| entry.name))
    }

    /// The values of the variables the owner bound for the program of `app`, by name.
    pub(super) fn of_program(&self, app: &AppRecord) -> Result<Env, Box<SurfaceError>> {
        let slots = app.manifest.secrets.iter();
        let slots = slots.filter(|secret| secret.target == GoatAppSecretTarget::SidecarEnv);
        let bound = slots.filter_map(|secret| Some((&secret.slot, app.vault_key(&secret.slot)?)));
        let value = |(slot, key): (&String, &str)| {
            Ok((slot.clone(), self.value(key, AppUse::Program)?.value))
        };
        bound.map(value).collect()
    }
}

/// Takes given values out of texts, in every form an answer may repeat them by accident. Whoever sends a value back in
/// pieces is not stopped by it.
#[derive(Default)]
pub struct Scrubs(Vec<SecretScrubber>);

impl Scrubs {
    pub fn of<'a>(values: impl IntoIterator<Item = &'a SecretPlaintext>) -> Self {
        let scrubber =
            |value: &SecretPlaintext| SecretScrubber::new(value.as_str().as_bytes(), None);
        Self(values.into_iter().map(scrubber).collect())
    }

    pub fn text(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for scrubber in &self.0 {
            text = scrubber.scrub_text(&text);
        }
        text
    }

    /// `value` without the values in any text, number or name of a field.
    pub fn json(&self, value: Value) -> Value {
        if self.0.is_empty() {
            return value;
        }
        match value {
            Value::String(text) => Value::String(self.text(&text)),
            Value::Number(number) => {
                let text = number.to_string();
                let scrubbed = self.text(&text);
                if scrubbed == text {
                    Value::Number(number)
                } else {
                    Value::String(scrubbed)
                }
            }
            Value::Array(items) => items.into_iter().map(|item| self.json(item)).collect(),
            Value::Object(fields) => {
                let fields = fields.into_iter();
                let scrubbed = fields.map(|(name, value)| (self.text(&name), self.json(value)));
                Value::Object(scrubbed.collect())
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use goat2_contracts::goat_app::GoatAppCaller::LocalAgent;
    use serde_json::json;

    use super::super::manage::tests::*;
    use super::*;

    #[test]
    fn a_value_leaves_no_trace_in_an_answer() {
        let (word, digits) = ("canary/of+one app", "8400123456");
        let values = [SecretPlaintext::new(word), SecretPlaintext::new(digits)];
        let scrubs = Scrubs::of(&values);
        let answer = json!({
            "content": [{"type": "text", "text": format!("got {word}, again {word}")}],
            word: {"n": 8_400_123_456_u64, "kept": 7, "url": "x?k=canary%2Fof%2Bone%20app"},
            "hex": "63616e6172792f6f662b6f6e6520617070",
            "base64": "Y2FuYXJ5L29mK29uZSBhcHA=",
        });
        let text = scrubs.json(answer).to_string();
        assert!(text.contains("got [REDACTED], again [REDACTED]"), "{text}");
        assert!(text.contains("\"kept\":7"), "{text}");
        for left in ["canary", "8400", "63616e", "Y2FuYXJ5"] {
            assert!(!text.contains(left), "{left}: {text}");
        }
        let same = json!({"n": 8_400_123_456_u64});
        assert_eq!(Scrubs::default().json(same.clone()), same);
    }

    /// A program gets the values the owner bound for it by their names, and ends when that changes or the fence comes on.
    #[tokio::test]
    async fn a_program_gets_its_secrets_and_ends_with_them() {
        let mut app = program_app();
        app["secrets"] = json!([{"slot": "API_KEY", "target": "sidecar_env"}]);
        let r = rig(&[(SHA_1, app, "v1")]);
        let bundle = r.install().await["bundleId"].clone();
        let consent = json!({"appId": "sheets", "sidecarConsent": true, "bundleId": bundle});
        r.rpc("set_permissions", consent).await.unwrap();
        let run = async || {
            r.programs();
            let ran = r.call(LocalAgent, "app.sheets.sum").await;
            (ran.is_ok(), r.programs())
        };
        assert_eq!(run().await, (true, vec!["open node".into()]));
        r.secret("KEY", KEY);
        let bind = |key: Value| json!({"appId": "sheets", "slot": "API_KEY", "vaultKeyRef": key});
        r.rpc("bind_secret", bind(json!("KEY"))).await.unwrap();
        assert_eq!(r.programs(), ["stop sheets"]);
        let with_key = format!("open node API_KEY={KEY}");
        assert_eq!(run().await, (true, vec![with_key]));

        r.fence(true);
        let start = Instant::now();
        while !r.programs().contains(&"stop all".to_owned()) {
            assert!(start.elapsed() < Duration::from_secs(20), "it still runs");
            tokio::time::sleep(Duration::from_millis(10)).await; // discipline-allow: test-fixed-sleep bounded poll of a condition, never a fixed wait
        }
        assert_eq!(run().await, (false, vec![]));
        r.rpc("bind_secret", bind(Value::Null)).await.unwrap();
        assert_eq!(run().await, (true, vec!["open node".into()]));
    }
}
