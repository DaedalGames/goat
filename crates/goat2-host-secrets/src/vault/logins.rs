//! Saving the login a person just used on a page. Nothing here says which entry it is or gives a value back.

use goat2_contracts::{SecretPlaintext, SecretScope, VaultLoginSaved, VaultLoginState};

use super::items::{LoginPayload, VaultItem, VaultPayload};
use super::records::Held;
use super::*;

/// A user name and password on one site.
pub struct PageLogin {
    pub origin: String,
    pub username: SecretPlaintext,
    pub password: SecretPlaintext,
}

impl ManagedSecretsVault {
    /// Saves a login, or gives the one with this site and user name a new password. Without \`replace\` another password
    /// stays, whatever [Self::check_login] said before: another window may have saved it since.
    pub fn save_login(
        &self,
        login: PageLogin,
        replace: bool,
    ) -> Result<VaultLoginSaved, VaultError> {
        validate_plaintext(&login.password)?;
        let site = saved_site(Some(&login.origin)).ok_or(VaultError::InvalidDomain)?;
        let _dir_guard = self.dir_lock.lock().unwrap_or_else(|p| p.into_inner());
        blocking(|| {
            let held = self.core.hold()?;
            if self.is_locked() {
                return Ok(VaultLoginSaved::Locked);
            }
            match self.find_login(&held, &site, &login)? {
                Some((_, true)) => Ok(VaultLoginSaved::Unchanged),
                Some(_) if !replace => Ok(VaultLoginSaved::Exists),
                Some((id, false)) => {
                    self.replace_held(&held, &id, login.password, true)?;
                    Ok(VaultLoginSaved::Updated)
                }
                None => {
                    let host = site
                        .split_once("://")
                        .map_or(site.as_str(), |(_, host)| host);
                    let item = VaultItem {
                        name: host.chars().take(MAX_MANAGED_SECRET_NAME_UTF16).collect(),
                        domain: Some(site.clone()),
                        access: None,
                        payload: VaultPayload::Login(LoginPayload {
                            username: login.username,
                            password: login.password,
                            totp: None,
                            previous_passwords: Vec::new(),
                        }),
                    };
                    let item = item.checked()?;
                    let (name, domain) = (item.name.clone(), item.domain.clone());
                    self.add_held(
                        &held,
                        name,
                        SecretScope::Global,
                        domain,
                        None,
                        Content::Item(item),
                    )?;
                    Ok(VaultLoginSaved::Created)
                }
            }
        })
    }

    /// What [Self::save_login] would find.
    pub fn check_login(&self, login: &PageLogin) -> Result<VaultLoginState, VaultError> {
        let site = saved_site(Some(&login.origin)).ok_or(VaultError::InvalidDomain)?;
        let _dir_guard = self.dir_lock.lock().unwrap_or_else(|p| p.into_inner());
        blocking(|| {
            let held = self.core.hold()?;
            if self.is_locked() {
                return Ok(VaultLoginState::Locked);
            }
            Ok(match self.find_login(&held, &site, login)? {
                None => VaultLoginState::New,
                Some((_, true)) => VaultLoginState::Same,
                Some((_, false)) => VaultLoginState::Changed,
            })
        })
    }

    /// The login with this site and user name, and whether it has this password. One that does not open may be it.
    fn find_login(
        &self,
        held: &Held<'_>,
        site: &str,
        login: &PageLogin,
    ) -> Result<Option<(String, bool)>, VaultError> {
        for entry in self.read_index()?.entries {
            let record = managed_record(&entry);
            if !self.core.is_item(&record)? {
                continue;
            }
            let item = match self.core.open_item_held(held, &record) {
                Ok(item) => item,
                Err(error) if saved_site(entry.domain.as_deref()).as_deref() == Some(site) => {
                    return Err(error);
                }
                Err(_) => continue,
            };
            if let VaultPayload::Login(saved) = &item.payload
                && saved_site(item.domain.as_deref()).as_deref() == Some(site)
                && saved
                    .username
                    .as_str()
                    .eq_ignore_ascii_case(login.username.as_str())
            {
                return Ok(Some((entry.id, saved.password == login.password)));
            }
        }
        Ok(None)
    }
}
