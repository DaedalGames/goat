//! What an account is called while the person gave it no name (`ServerProviderEntry::account_name`): what its own
//! sign-in says it is. Computed from the latest check each time the list is built and never stored, so it follows a
//! new sign-in and can never be mistaken for a name the person typed.

use std::collections::HashMap;

use goat2_contracts::account_settings::MAX_ACCOUNT_NAME_CHARS;

use super::mcp_list::mask_emails;
use super::*;

/// Fills `account_name` on every row of the list that may have one: a signed-in account of a provider with several.
/// Registry agents share a driver and are separate programs, not accounts. Two accounts of a provider that would read
/// the same carry their ids. `accepted` is the account of a sign-in that just succeeded, for the moment in which the row
/// is still being checked.
pub(super) fn fill<'a>(
    rows: &mut [ServerProviderEntry],
    accepted: impl Fn(&str) -> Option<&'a ServerProviderAuth>,
) {
    let mut accounts: HashMap<&str, usize> = HashMap::new();
    for row in rows.iter() {
        *accounts.entry(&row.driver).or_default() += 1;
    }
    let names: Vec<Option<String>> = rows
        .iter()
        .map(|row| {
            let several = row.driver != ACP_REGISTRY && accounts[row.driver.as_str()] > 1;
            let auth = match row.probe.auth.status {
                ServerProviderAuthStatus::Unknown => accepted(row.instance_id.as_str()),
                _ => None,
            };
            several
                .then(|| signed_in_as(&row.driver, auth.unwrap_or(&row.probe.auth)))
                .flatten()
        })
        .collect();
    // What each account reads as, by provider: the typed name wins.
    let mut shown: HashMap<(&str, String), usize> = HashMap::new();
    for (row, name) in rows.iter().zip(&names) {
        if let Some(name) = row.display_name.as_ref().or(name.as_ref()) {
            *shown.entry((&row.driver, name.to_lowercase())).or_default() += 1;
        }
    }
    let names: Vec<Option<String>> = rows
        .iter()
        .zip(names)
        .map(|(row, name)| {
            let name = name?;
            let same = shown.get(&(row.driver.as_str(), name.to_lowercase()));
            // A typed name is counted in place of this one, so one match is already another account.
            let own = usize::from(row.display_name.is_none());
            Some(if same.copied().unwrap_or(0) > own {
                format!("{name} ({})", row.instance_id)
            } else {
                name
            })
        })
        .collect();
    for (row, name) in rows.iter_mut().zip(names) {
        row.account_name = name;
    }
}

/// Who the account's sign-in says it is: its masked address, else its organization or plan. Names no token, key,
/// endpoint or account id.
fn signed_in_as(driver: &str, auth: &ServerProviderAuth) -> Option<String> {
    if auth.status != ServerProviderAuthStatus::Authenticated {
        return None;
    }
    goat2_contracts::usage_account_identity(driver, auth.email.as_deref(), None)
        .map(|account| account.label)
        .or_else(|| {
            [&auth.label, &auth.plan_tier]
                .into_iter()
                .filter_map(|text| one_line(text.as_deref()?))
                .next()
        })
}

fn one_line(text: &str) -> Option<String> {
    let text = text.trim();
    let fits = !text.is_empty()
        && text.chars().count() <= MAX_ACCOUNT_NAME_CHARS
        && !text.chars().any(char::is_control)
        && !text.contains("://")
        && goat2_secret_redaction::redact_diagnostic(text) == text;
    // An address that cannot be masked (alice@localhost) names nobody, so what is left must hold none.
    let masked = fits.then(|| mask_emails(text))?;
    let hidden = masked.replace("\u{2022}\u{2022}\u{2022}@", "");
    (!hidden.contains(['@', '\u{ff20}'])).then_some(masked)
}

#[cfg(test)]
#[path = "account_name_tests.rs"]
mod tests;
