//! Version 1 of the account view's JSON-lines protocol.

use std::{
    io::{self, BufRead, Write},
    sync::Arc,
};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex, Notify};

use super::{
    add::Step, app::Sel, connect, perform, prefs, view, App, Ctx, Effect, Msg, Notice, Options,
};

#[derive(Deserialize)]
struct Target {
    provider: String,
    account_ref: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Request {
    Snapshot {
        #[serde(flatten, default)]
        target: Option<Target>,
    },
    Help {
        #[serde(flatten, default)]
        target: Option<Target>,
    },
    Pause(Target),
    SwitchProvider(Target),
    Hide(Target),
    Unhide {
        provider: String,
    },
    CycleRanking(Target),
    MoveUp(Target),
    MoveDown(Target),
    Add {
        provider: String,
        name: String,
    },
    Relogin(Target),
    Delete(Target),
    ConfirmDelete,
    CompleteLogin {
        code: String,
    },
    Cancel,
}

pub fn run_commands_v1(options: Options) -> anyhow::Result<()> {
    anyhow::ensure!(
        options.token.is_none(),
        "use the admin token environment or file"
    );
    let mut client = connect(&options)?;
    client.redact_error_bodies();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut app = App::new(client.base().to_string());
    app.apply_prefs(prefs::load());
    let ctx = Ctx {
        client,
        tx,
        refresh: Arc::new(Notify::new()),
        config: options.config,
        commands: true,
        edit_lock: Arc::new(Mutex::new(())),
    };
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let response = match serde_json::from_str(&line) {
            Ok(request) => runtime.block_on(handle(&mut app, &ctx, &mut rx, request)),
            Err(_) => error("invalid v1 request"),
        };
        serde_json::to_writer(&mut output, &response)?;
        writeln!(output)?;
        output.flush()?;
    }
    Ok(())
}

fn key(app: &mut App, code: KeyCode) -> Effect {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn error(message: impl Into<String>) -> Value {
    json!({"status": "error", "message": message.into()})
}

fn reply(app: &App, notice: Option<Notice>) -> Value {
    let hint = view::footer_hint(app);
    match notice {
        Some(Notice::Info(message)) => json!({"status": "ok", "hint": hint, "message": message}),
        Some(Notice::Error(message)) => {
            json!({"status": "error", "hint": hint, "message": message})
        }
        None => json!({"status": "ok", "hint": hint}),
    }
}

fn snapshot(app: &App) -> Value {
    let providers: Vec<_> = app
        .snapshot
        .providers
        .iter()
        .map(|provider| {
            let accounts: Vec<_> = provider
                .rows
                .iter()
                .map(|row| {
                    json!({
                        "name": row.account.name,
                        "account_ref": row.account_ref(),
                        "paused": row.account.paused,
                        "state": row.state.label(),
                    })
                })
                .collect();
            json!({
                "name": provider.name,
                "on": provider.is_on(),
                "ranking": provider.mode_with_pool(provider.weekly_reset).label(),
                "account_kind": provider.account_kind(),
                "accounts": accounts,
            })
        })
        .collect();
    json!({
        "status": "ok",
        "providers": providers,
        "hidden": app.hidden_names(),
        "order": app.provider_order,
        "hint": view::footer_hint(app),
    })
}

fn select(app: &mut App, target: Target) -> Result<(), &'static str> {
    let provider = app
        .snapshot
        .provider(&target.provider)
        .ok_or("provider is no longer in the pool")?;
    if let Some(account_ref) = &target.account_ref {
        if !provider
            .rows
            .iter()
            .any(|row| row.account_ref() == Some(account_ref.as_str()))
        {
            return Err("account ref is no longer in the provider");
        }
    }
    app.selected = Some(Sel {
        provider: target.provider,
        account: target.account_ref,
    });
    Ok(())
}

async fn refresh(app: &mut App, ctx: &Ctx) -> Result<(), String> {
    let snapshot = ctx
        .client
        .fetch_pool()
        .await
        .map_err(|error| ctx.detail(error))?;
    app.on_poll(Ok(snapshot));
    Ok(())
}

async fn handle(
    app: &mut App,
    ctx: &Ctx,
    rx: &mut mpsc::UnboundedReceiver<Msg>,
    request: Request,
) -> Value {
    app.notice = None;
    let pending = app.delete_confirm.is_some() || app.dialog.is_some();
    let help = matches!(&request, Request::Help { .. });
    match request {
        Request::Snapshot { target } | Request::Help { target } => {
            if let Err(message) = refresh(app, ctx).await {
                return error(message);
            }
            if let Some(target) = target.filter(|_| !pending) {
                if let Err(message) = select(app, target) {
                    return error(message);
                }
            } else if !pending {
                app.selected = None;
            }
            let mut response = snapshot(app);
            if help {
                response["help"] = json!(view::help_text());
            }
            response
        }
        Request::Cancel => {
            key(app, KeyCode::Esc);
            reply(app, None)
        }
        Request::ConfirmDelete if app.delete_confirm.is_some() => {
            let selected = app.selected.clone();
            if let Err(message) = refresh(app, ctx).await {
                return error(message);
            }
            let confirm = app.delete_confirm.as_ref().expect("checked above");
            let still_present = selected
                .filter(|selected| selected.provider == confirm.provider)
                .and_then(|selected| selected.account)
                .and_then(|account_ref| {
                    app.snapshot.provider(&confirm.provider).map(|provider| {
                        provider.account_kind() == Some(confirm.kind)
                            && provider.rows.iter().any(|row| {
                                row.account_ref() == Some(&account_ref)
                                    && row.account.name == confirm.name
                            })
                    })
                })
                .unwrap_or(false);
            if !still_present {
                app.delete_confirm = None;
                return error("account changed since confirmation was requested");
            }
            if let Err(failure) = ctx.client.require_write_access().await {
                return error(ctx.detail(failure));
            }
            let effect = key(app, KeyCode::Char('y'));
            execute(app, ctx, rx, effect).await
        }
        Request::CompleteLogin { code }
            if app
                .dialog
                .as_ref()
                .is_some_and(|dialog| dialog.step == Step::Code) =>
        {
            if code.trim().is_empty() {
                return error("paste the authorization code or callback URL");
            }
            app.on_paste(&code);
            let effect = key(app, KeyCode::Enter);
            execute(app, ctx, rx, effect).await
        }
        Request::ConfirmDelete | Request::CompleteLogin { .. } => {
            error("no matching operation is pending")
        }
        _ if pending => error("finish or cancel the pending operation"),
        Request::Unhide { provider } => {
            let Some(at) = app.hidden_names().iter().position(|name| *name == provider) else {
                return error("provider is not hidden");
            };
            key(app, KeyCode::Char('u'));
            if let Some(picker) = &mut app.unhide {
                picker.at = at;
            }
            let effect = key(app, KeyCode::Enter);
            execute(app, ctx, rx, effect).await
        }
        action => {
            if let Err(message) = refresh(app, ctx).await {
                return error(message);
            }
            let (target, shortcut, name) = match action {
                Request::Pause(target) => {
                    if target.account_ref.is_none() {
                        return error("pause requires an account ref");
                    }
                    (target, KeyCode::Char('p'), None)
                }
                Request::SwitchProvider(target) => (target, KeyCode::Char('o'), None),
                Request::Hide(target) => (target, KeyCode::Char('h'), None),
                Request::CycleRanking(target) => (target, KeyCode::Char('m'), None),
                Request::MoveUp(target) => (target, KeyCode::Up, None),
                Request::MoveDown(target) => (target, KeyCode::Down, None),
                Request::Relogin(target) => (target, KeyCode::Char('r'), None),
                Request::Delete(target) => (target, KeyCode::Char('d'), None),
                Request::Add { provider, name } => {
                    let target = Target {
                        provider,
                        account_ref: None,
                    };
                    if !app
                        .snapshot
                        .provider(&target.provider)
                        .is_some_and(|provider| provider.account_kind().is_some())
                    {
                        return error("provider cannot add accounts from the admin API");
                    }
                    (target, KeyCode::Char('a'), Some(name))
                }
                _ => unreachable!("handled above"),
            };
            if let Err(message) = select(app, target) {
                return error(message);
            }
            let is_move = matches!(shortcut, KeyCode::Up | KeyCode::Down);
            let moves_account = is_move
                && app
                    .selected
                    .as_ref()
                    .is_some_and(|selected| selected.account.is_some());
            if shortcut == KeyCode::Char('m') || moves_account {
                if let Err(failure) = ctx.client.require_write_access().await {
                    return error(ctx.detail(failure));
                }
            }
            let modifiers = if is_move {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            let mut effect = app.on_key(KeyEvent::new(shortcut, modifiers));
            if let Some(name) = name {
                // Use the form's validator and preserve its accepted input.
                if let Some(dialog) = &mut app.dialog {
                    dialog.name = name;
                }
                effect = key(app, KeyCode::Enter);
                if let Some(message) = app.dialog.as_ref().and_then(|dialog| dialog.error.clone()) {
                    app.close_dialog();
                    return error(message);
                }
            }
            if let Some(confirm) = &app.delete_confirm {
                return json!({
                    "status": "confirm_delete",
                    "provider": confirm.provider,
                    "name": confirm.name,
                    "hint": view::footer_hint(app),
                });
            }
            execute(app, ctx, rx, effect).await
        }
    }
}

async fn execute(
    app: &mut App,
    ctx: &Ctx,
    rx: &mut mpsc::UnboundedReceiver<Msg>,
    effect: Effect,
) -> Value {
    match effect {
        Effect::None | Effect::MouseCapture(_) => {
            return match app.current_notice() {
                Some(Notice::Info(message) | Notice::Error(message)) => error(message.clone()),
                None => reply(app, None),
            };
        }
        _ => perform(ctx, effect),
    }
    // With no terminal or poller there is only one operation in flight. Its
    // notice or OAuth result is the reply, after applying any state updates.
    while let Some(message) = rx.recv().await {
        match message {
            Msg::Pool(result) => app.on_poll(result),
            Msg::RanksFailed(provider) => app.on_ranks_failed(&provider),
            Msg::RanksCleared(provider) => app.on_ranks_cleared(&provider),
            Msg::WeeklyResetSet(provider, effective) => {
                app.on_weekly_reset_set(&provider, effective)
            }
            Msg::Notice(notice) => return reply(app, Some(notice)),
            Msg::AddStarted(Ok(url)) => {
                if let Some(dialog) = &mut app.dialog {
                    dialog.on_started(Ok(url.clone()));
                    return json!({
                        "status": "authorize",
                        "url": url,
                        "account_kind": dialog.target().kind,
                        "hint": view::footer_hint(app),
                    });
                }
                return error("login dialog was closed");
            }
            Msg::AddStarted(Err(message)) => {
                app.close_dialog();
                return error(message);
            }
            Msg::AddCompleted(Ok(notice)) => {
                app.close_dialog();
                return reply(app, Some(notice));
            }
            Msg::AddCompleted(Err(message)) => {
                if let Some(dialog) = &mut app.dialog {
                    dialog.on_completed(Err(message.clone()));
                }
                return json!({"status": "error", "message": message, "retry_login": true, "hint": view::footer_hint(app)});
            }
            _ => unreachable!("terminal-only event"),
        }
    }
    error("command did not finish")
}
