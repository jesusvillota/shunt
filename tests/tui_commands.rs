#![cfg(feature = "tui")]

use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get, patch, post},
    Json, Router,
};
use serde_json::{json, Value};

#[derive(Default)]
struct Pool {
    work_paused: bool,
    weekly: bool,
    deleted: bool,
    read_only: bool,
}

#[tokio::test]
async fn account_commands_share_gateway_config_and_display_behavior() {
    let state = Arc::new(Mutex::new(Pool::default()));
    let app = Router::new()
        .route("/admin/api/session", get(|State(state): State<Arc<Mutex<Pool>>>| async move {
            let access = if state.lock().unwrap().read_only { "read" } else { "write" };
            Json(json!({"access":access}))
        }))
        .route("/admin/api/pool", get({
            let state = state.clone();
            move || async move {
                let pool = state.lock().unwrap();
                Json(json!({"providers": [{
                    "provider":"codex","auth":"chatgpt_oauth","sort_by_weekly_reset":pool.weekly,
                    "accounts":[
                        {"name":"work","account_ref":"exact/ref","paused":pool.work_paused},
                        {"name":"spare","account_ref":"spare-ref","paused":true}
                    ]
                }]}))
            }
        }).patch(|State(state): State<Arc<Mutex<Pool>>>, Json(body): Json<Value>| async move {
            assert_eq!(body["provider"], "codex");
            state.lock().unwrap().weekly = body["sort_by_weekly_reset"].as_bool().unwrap();
            StatusCode::NO_CONTENT
        }))
        .route("/admin/api/pool/{provider}/accounts/{reference}", patch(
            |State(state): State<Arc<Mutex<Pool>>>, Path((provider, reference)): Path<(String, String)>, Json(body): Json<Value>| async move {
                assert_eq!((provider.as_str(), reference.as_str()), ("codex", "exact/ref"));
                state.lock().unwrap().work_paused = body["paused"].as_bool().unwrap();
                StatusCode::NO_CONTENT
            },
        ))
        .route("/admin/api/accounts/codex", post(|Json(body): Json<Value>| async move {
            assert!(matches!(body["name"].as_str(), Some("new" | "work")));
            Json(json!({"authorize_url":"https://example.invalid/authorize"}))
        }))
        .route("/admin/api/accounts/codex/new/complete", post(|Json(body): Json<Value>| async move {
            if body["code"] == "accepted-placeholder" {
                (StatusCode::NO_CONTENT, String::new())
            } else {
                (StatusCode::BAD_REQUEST, body["code"].as_str().unwrap().to_string())
            }
        }))
        .route("/admin/api/accounts/codex/work", delete(|State(state): State<Arc<Mutex<Pool>>>| async move {
            state.lock().unwrap().deleted = true;
            StatusCode::NO_CONTENT
        }))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let home = std::env::temp_dir().join(format!("shunt-tui-commands-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let config = home.join("shunt.toml");
    let original = "[providers.codex]\naccounts = [{name = 'work'}, {name = 'spare'}]\n";
    std::fs::write(&config, original).unwrap();
    let state_for_child = state.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut child = Command::new(env!("CARGO_BIN_EXE_shunt"))
            .args(["tui", "--commands-v1", "--url", &url, "--config"])
            .arg(&config)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("SHUNT_ADMIN_TOKEN", "test-placeholder")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut request = |body: Value| {
            writeln!(input, "{body}").unwrap();
            let mut line = String::new();
            output.read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(&line).expect("one JSON response per request")
        };
        let snapshot = request(json!({"action":"snapshot"}));
        assert_eq!(
            snapshot["providers"][0]["accounts"][0]["account_ref"],
            "exact/ref"
        );
        assert!(snapshot["hint"].as_str().unwrap().contains("M: models"));
        let header = request(json!({"action":"help","provider":"codex"}));
        assert!(header["hint"].as_str().unwrap().contains("Space fold"));
        assert!(header["help"].as_str().unwrap().contains("Shift+"));
        assert_eq!(
            request(json!({"action":"pause","provider":"codex","account_ref":"work"}))["status"],
            "error"
        );
        for paused in [true, false] {
            assert_eq!(
                request(json!({"action":"pause","provider":"codex","account_ref":"exact/ref"}))
                    ["status"],
                "ok"
            );
            assert_eq!(state_for_child.lock().unwrap().work_paused, paused);
        }
        for paused in [true, false] {
            assert_eq!(
                request(json!({"action":"switch_provider","provider":"codex"}))["status"],
                "ok"
            );
            assert_eq!(state_for_child.lock().unwrap().work_paused, paused);
        }
        assert_eq!(
            request(json!({"action":"hide","provider":"codex"}))["status"],
            "ok"
        );
        assert_eq!(
            request(json!({"action":"snapshot"}))["hidden"],
            json!(["codex"])
        );
        assert!(home.join(".shunt/top.json").is_file());
        assert_eq!(
            request(json!({"action":"unhide","provider":"codex"}))["status"],
            "ok"
        );
        assert_eq!(
            request(json!({"action":"cycle_ranking","provider":"codex"}))["status"],
            "ok"
        );
        assert!(state_for_child.lock().unwrap().weekly);
        assert_eq!(
            request(json!({"action":"cycle_ranking","provider":"codex"}))["status"],
            "ok"
        );
        assert!(std::fs::read_to_string(&config)
            .unwrap()
            .contains("priority"));

        assert_eq!(
            request(json!({"action":"add","provider":"codex","name":"Bad Name"}))["status"],
            "error"
        );
        assert_eq!(
            request(json!({"action":"relogin","provider":"codex","account_ref":"exact/ref"}))
                ["status"],
            "authorize"
        );
        assert_eq!(request(json!({"action":"cancel"}))["status"], "ok");
        let oauth = request(json!({"action":"add","provider":"codex","name":"new"}));
        assert_eq!(oauth["url"], "https://example.invalid/authorize");
        let rejected = request(json!({"action":"complete_login","code":"rejected-placeholder"}));
        assert_eq!(rejected["retry_login"], true);
        assert!(!rejected.to_string().contains("rejected-placeholder"));
        assert_eq!(
            request(json!({"action":"complete_login","code":"accepted-placeholder"}))["status"],
            "ok"
        );
        assert!(std::fs::read_to_string(&config).unwrap().contains("new"));

        let delete = json!({"action":"delete","provider":"codex","account_ref":"exact/ref"});
        assert_eq!(request(delete.clone())["status"], "confirm_delete");
        assert_eq!(request(json!({"action":"cancel"}))["status"], "ok");
        assert_eq!(
            request(json!({"action":"confirm_delete"}))["status"],
            "error"
        );
        assert!(!state_for_child.lock().unwrap().deleted);
        assert_eq!(request(delete)["name"], "work");
        let before = std::fs::read_to_string(&config).unwrap();
        state_for_child.lock().unwrap().read_only = true;
        let denied = request(json!({"action":"confirm_delete"}));
        assert!(denied["message"].as_str().unwrap().contains("read-only"));
        assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
        assert!(!state_for_child.lock().unwrap().deleted);
        state_for_child.lock().unwrap().read_only = false;
        assert_eq!(request(json!({"action":"confirm_delete"}))["status"], "ok");
        assert!(state_for_child.lock().unwrap().deleted);
        assert!(!std::fs::read_to_string(&config).unwrap().contains("work"));
        drop(input);
        assert!(child.wait().unwrap().success());
        std::fs::remove_dir_all(&home).unwrap();
    })
    .await;
    server.abort();
    result.unwrap();
}
