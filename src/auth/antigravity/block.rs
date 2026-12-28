//! Accounts Google has disabled for a Terms of Service violation.
//!
//! The verdict is permanent and only Google can lift it, so it is kept on disk,
//! in `<name>.blocked` beside the credential: a restart must not send the
//! account one more request. Signing the account in again, or deleting the
//! file, lifts the block.

use std::{fs, io, path::PathBuf};

use crate::config::AccountConfig;

/// The phrase Google's `403` carries for a disabled account.
const TOS_PHRASE: &str = "disabled in this account for violation of Terms of Service";

pub(crate) fn is_tos_refusal(status: axum::http::StatusCode, body: &str) -> bool {
    status == axum::http::StatusCode::FORBIDDEN && body.contains(TOS_PHRASE)
}

fn marker_path(account: &AccountConfig) -> PathBuf {
    account
        .credentials
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| super::store::account_path(&account.name))
        .with_extension("blocked")
}

pub(crate) fn is_blocked(account: &AccountConfig) -> bool {
    marker_path(account).exists()
}

/// Known limit: if this write fails the block holds only until the next sync
/// with disk, and the account is refused (and marked) again on its next use.
pub(crate) fn mark(account: &AccountConfig, reason: &str) {
    let path = marker_path(account);
    if let Err(error) = fs::write(&path, reason) {
        tracing::warn!(account = %account.name, %error, "failed to save the Antigravity block");
    }
}

pub(crate) fn clear(credential_path: &std::path::Path) -> io::Result<()> {
    match fs::remove_file(credential_path.with_extension("blocked")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}
