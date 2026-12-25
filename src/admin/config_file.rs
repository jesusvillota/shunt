//! Admin routes that edit the gateway's `shunt.toml`: a provider's account
//! ranking and its account list. The config file watcher applies each edit.

use std::collections::HashSet;

use axum::{
    extract::{rejection::JsonRejection, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;

use super::*;
use crate::config_edit;

#[derive(Deserialize)]
pub(super) struct RankingBody {
    /// Every account of the provider's pool, best first.
    order: Vec<String>,
}

pub(super) async fn set_ranking(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
    body: Result<Json<RankingBody>, JsonRejection>,
) -> Response {
    let state = state.refreshed();
    if let Some(response) = refuse(&state, &headers) {
        return response;
    }
    let Ok(Json(RankingBody { order })) = body else {
        return bad_request("invalid JSON body");
    };
    let Some(provider_cfg) = state.config.providers.get(&provider) else {
        return not_found();
    };
    let accounts = match managed_pool_accounts(&provider, provider_cfg).await {
        Ok(accounts) => accounts,
        Err(response) => return response,
    };
    // A partial or unknown list would add bogus accounts or leave old ranks.
    let pool: HashSet<&str> = accounts.iter().map(|a| a.name.as_str()).collect();
    let named: HashSet<&str> = order.iter().map(String::as_str).collect();
    if named != pool || order.len() != pool.len() {
        return bad_request("order must list every account of the provider exactly once");
    }
    let ranks: Vec<(String, u32)> = order.iter().cloned().zip(1..).collect();
    let target = provider.clone();
    let config_path = state.admin_stores.config_path.get().cloned();
    let result = edit(&state, move |text| {
        // `order` was checked against the running config. If the file no longer
        // loads, that list is stale and could put a deleted account back.
        if let Some(path) = &config_path {
            config_edit::check_loadable(path, text, text)?;
        }
        let changed = config_edit::set_priorities(text, &target, &ranks, &order)?;
        Ok((changed, ()))
    })
    .await;
    match result {
        Ok(()) => json_secure(json!({"ok": true})),
        Err(response) => response,
    }
}

pub(super) async fn clear_ranking(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
) -> Response {
    let state = state.refreshed();
    if let Some(response) = refuse(&state, &headers) {
        return response;
    }
    if !state.config.providers.contains_key(&provider) {
        return not_found();
    }
    let result = edit(&state, move |text| {
        Ok((config_edit::clear_priorities(text, &provider)?, ()))
    })
    .await;
    match result {
        Ok(()) => json_secure(json!({"ok": true})),
        Err(response) => response,
    }
}

pub(super) async fn include_account(
    State(state): State<AppState>,
    Path((provider, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let state = state.refreshed();
    if let Some(response) = refuse(&state, &headers) {
        return response;
    }
    if claude_store::validate_account_name(&name).is_err() {
        return bad_request("account name must match [a-z0-9-]+");
    }
    if !state.config.providers.contains_key(&provider) {
        return not_found();
    }
    let result = edit(&state, move |text| {
        Ok((config_edit::include_account(text, &provider, &name)?, ()))
    })
    .await;
    match result {
        Ok(()) => json_secure(json!({"ok": true})),
        Err(response) => response,
    }
}

/// Take `name` out of the provider's list and out of client pins. The stored
/// credential is deleted by the account-store route, which callers run after
/// this one: this edit can be refused, and a credential cannot be restored.
pub(super) async fn remove_account(
    State(state): State<AppState>,
    Path((provider, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let state = state.refreshed();
    if let Some(response) = refuse(&state, &headers) {
        return response;
    }
    if !state.config.providers.contains_key(&provider) {
        return not_found();
    }
    let result = edit(&state, move |text| {
        let removed = config_edit::remove_account(text, &provider, &name)?;
        let (pinned, narrowed, released) = config_edit::remove_from_client_pins(
            removed.as_deref().unwrap_or(text),
            &provider,
            &name,
        )?;
        Ok((pinned.or(removed), (narrowed, released)))
    })
    .await;
    match result {
        Ok((narrowed, released)) => {
            json_secure(json!({"ok": true, "narrowed": narrowed, "released": released}))
        }
        Err(response) => response,
    }
}

fn refuse(state: &AppState, headers: &HeaderMap) -> Option<Response> {
    let Some(authok) = authenticate(state, headers) else {
        return Some(unauthorized());
    };
    require_write(&authok).or_else(|| check_csrf(&authok.kind, headers))
}

/// Run one edit of the config file. A refused edit is a `409` carrying only the
/// top-level reason: error sources may quote the file, which holds secrets.
async fn edit<T: Send + 'static>(
    state: &AppState,
    change: impl FnOnce(&str) -> anyhow::Result<(Option<String>, T)> + Send + 'static,
) -> Result<T, Response> {
    let Some(path) = state.admin_stores.config_path.get() else {
        return Err(refused("the gateway runs without a config file"));
    };
    let _guard = state.admin_stores.config_edit.lock().await;
    let path = config_edit::locate(Some(path)).map_err(|e| refused(&e.to_string()))?;
    let task = tokio::task::spawn_blocking(move || {
        let mut extra = None;
        config_edit::apply(&path, |text| {
            let (changed, value) = change(text)?;
            extra = Some(value);
            Ok(changed)
        })?;
        extra.ok_or_else(|| anyhow::anyhow!("config edit did not run"))
    });
    match task.await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(refused(&error.to_string())),
        Err(error) => {
            tracing::error!(%error, "admin: config edit task failed");
            Err(internal("config edit failed"))
        }
    }
}

fn refused(message: &str) -> Response {
    ShuntError::new(StatusCode::CONFLICT, "invalid_request_error", message).into_response()
}
