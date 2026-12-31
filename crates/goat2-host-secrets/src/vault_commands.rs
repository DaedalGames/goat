//! What the Vault answers to a person's commands. The caller has checked who sent them.

use std::path::PathBuf;

use goat2_contracts::{
    AgentSurfaceErrorCode as Code, ClientFrame, CommandError, CommandValue, HostSecret, ThreadId,
    VaultReply,
};

use crate::requests::{Clock, SecretRequests};
use crate::vault::{CreateManagedSecretInput, ManagedSecretsVault, VaultError};

type Reply = Result<CommandValue, CommandError>;

/// The Vault of this host.
pub struct VaultPlace {
    pub secrets_dir: PathBuf,
    pub clock: Clock,
}

fn refusal(code: Code, reason: &str, message: &str) -> CommandError {
    CommandError {
        code,
        reason: reason.to_owned(),
        message: message.to_owned(),
        retryable: false,
        details: None,
    }
}

pub fn vault_command_error(err: VaultError) -> CommandError {
    let (code, reason) = match err {
        VaultError::InvalidName => (Code::InvalidRequest, "invalid_name"),
        VaultError::InvalidDomain
        | VaultError::InvalidDescription
        | VaultError::EmptyValue
        | VaultError::ValueTooLarge
        | VaultError::Refused
        | VaultError::InvalidId => (Code::InvalidRequest, "invalid_request"),
        VaultError::AlreadyExists => (Code::Conflict, "already_exists"),
        VaultError::NotFound => (Code::NotFound, "secret_not_found"),
        VaultError::CapacityReached => (Code::ResourceExhausted, "resource_exhausted"),
        VaultError::Unavailable => (Code::Unavailable, "not_available"),
        VaultError::Locked => (Code::FailedPrecondition, "vault_locked"),
        VaultError::TryLater => (Code::ResourceExhausted, "try_later"),
        VaultError::Storage | VaultError::UnlistedValues => (Code::Internal, "internal"),
    };
    CommandError {
        retryable: err == VaultError::TryLater,
        ..refusal(code, reason, &err.to_string())
    }
}

/// Shows a field only after the person confirmed on this computer. No host can ask for that yet.
pub fn confirmation_required() -> CommandError {
    refusal(
        Code::FailedPrecondition,
        "confirmation_required",
        "This computer cannot ask you to confirm this yet.",
    )
}

pub async fn run_vault_op<T, F>(place: VaultPlace, op: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce(ManagedSecretsVault) -> Result<T, VaultError> + Send + 'static,
{
    let done = tokio::task::spawn_blocking(move || {
        op(ManagedSecretsVault::open(place.secrets_dir, place.clock)?)
    });
    let done = done.await;
    done.map_err(|_| refusal(Code::Internal, "internal", "secrets vault task failed"))?
        .map_err(vault_command_error)
}

fn vault(reply: VaultReply) -> CommandValue {
    CommandValue {
        vault: Some(Box::new(reply)),
        ..CommandValue::default()
    }
}

/// Every Vault command except hold_composer_secret, whose value never reaches the Vault.
pub async fn vault_command(place: VaultPlace, frame: ClientFrame) -> Reply {
    if frame.client_request_id().is_none_or(str::is_empty) {
        let why = "clientRequestId is empty";
        return Err(refusal(Code::InvalidRequest, "invalid_request", why));
    }
    let answer = move |v: ManagedSecretsVault| {
        let mut value = CommandValue::default();
        match frame {
            ClientFrame::ListSecrets { .. } => value.secrets = Some(Box::new(v.list()?)),
            ClientFrame::CreateSecret {
                name,
                scope,
                domain,
                description,
                value: secret,
                ..
            } => {
                let input = CreateManagedSecretInput {
                    name,
                    scope,
                    domain,
                    description,
                    value: secret,
                };
                value.secret = Some(Box::new(v.create(input)?));
            }
            ClientFrame::RotateSecret {
                id, value: secret, ..
            } => value.secret = Some(Box::new(v.rotate(&id, secret)?)),
            ClientFrame::RevokeSecret { id, .. } => {
                value.revoked_secret_id = Some(Box::new(v.revoke(&id)?));
            }
            ClientFrame::UpdateSecretMetadata { id, patch, .. } => {
                value.secret = Some(Box::new(v.update_metadata(&id, patch)?));
            }
            ClientFrame::VaultTotpCode { id, .. } => {
                let (code, until) = v.current_code(&id)?;
                let expires_at = goat2_engine_api::rfc3339_ms(until);
                value = vault(VaultReply::TotpCode { code, expires_at });
            }
            ClientFrame::ListVaultAudit { id, cursor, .. } => {
                let (entries, next_cursor) = v.history(id.as_deref(), cursor.as_deref())?;
                value = vault(VaultReply::Audit {
                    entries,
                    next_cursor,
                });
            }
            ClientFrame::LockVault { .. } => {
                v.lock()?;
                value = vault(VaultReply::LockState { locked: true });
            }
            ClientFrame::UnlockVault {
                passphrase: Some(passphrase),
                ..
            } => {
                v.unlock(HostSecret::new(passphrase.as_str().to_owned()))?;
                let locked = v.is_locked();
                value = vault(VaultReply::LockState { locked });
            }
            _ => return Err(VaultError::Refused),
        }
        Ok(value)
    };
    run_vault_op(place, answer).await
}

/// Keeps a secret out of the message it was typed into.
pub async fn hold_composer_secret(
    requests: &SecretRequests,
    thread_id: &ThreadId,
    client_request_id: &str,
    value: &goat2_contracts::SecretPlaintext,
) -> Result<CommandValue, goat2_contracts::SecretRequestFailureReason> {
    let held = requests.hold_composer_secret(thread_id, client_request_id, value);
    let (held_id, until) = held.await.map_err(|error| error.reason)?;
    Ok(vault(VaultReply::Held {
        held_id: held_id.as_str().to_owned(),
        expires_at: goat2_engine_api::rfc3339_ms(until),
    }))
}
