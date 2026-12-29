//! Stopping one account through `shunt admin`, end to end with the real binary:
//! the file is edited, the running gateway applies it, and a restarted gateway
//! sends the stopped account nothing.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{json, Value};
use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};

const ADMIN: &str = "stop-test-0123456789abcdef0123456789";

struct Gateway(Child);

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The binary with an empty environment and HOME, so no real store is read.
fn shunt(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_shunt"));
    command
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("SHUNT_ADMIN_TOKEN", ADMIN)
        .env("SHUNT_ADMIN_TOKENS", format!("ops:{ADMIN}"));
    command
}

fn run_gateway(home: &Path, config: &str) -> Gateway {
    Gateway(
        shunt(home, &["run", "--config", config])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

fn admin(home: &Path, config: &str, method: &str, path: &str, body: &str) -> (bool, String) {
    let mut child = shunt(
        home,
        &["admin", method, path, "--body-stdin", "--config", config],
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), body.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    (
        output.status.success(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

fn pool_disabled(home: &Path, config: &str) -> Option<Vec<(String, bool)>> {
    let output = shunt(home, &["--config", config, "pool", "--json"])
        .output()
        .unwrap();
    let pool: Value = serde_json::from_slice(&output.stdout).ok()?;
    let provider = pool["providers"]
        .as_array()?
        .iter()
        .find(|provider| provider["provider"] == "claude")?;
    Some(
        provider["accounts"]
            .as_array()?
            .iter()
            .map(|account| {
                (
                    account["name"].as_str().unwrap().to_string(),
                    account["disabled"].as_bool().unwrap(),
                )
            })
            .collect(),
    )
}

async fn wait_for(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done().await {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn tokens_seen(upstream: &MockServer) -> Vec<String> {
    upstream
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter_map(|request| request.headers.get("authorization"))
        .map(|value| value.to_str().unwrap().to_string())
        .collect()
}

fn credential(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(format!("{name}.json"));
    let credential = json!({"claudeAiOauth": {
        "accessToken": format!("token-{name}"),
        "refreshToken": "r",
        "expiresAt": 4_000_000_000_000u64,
    }});
    std::fs::write(&path, credential.to_string()).unwrap();
    path
}

#[tokio::test]
async fn a_stopped_account_is_saved_and_gets_no_calls_after_a_restart() {
    let upstream = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "five_hour": {"utilization": 1.0},
        })))
        .mount(&upstream)
        .await;

    let home = std::env::temp_dir().join(format!("shunt-account-stop-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let config_path = home.join("shunt.toml");
    let (a, b) = (credential(&home, "a"), credential(&home, "b"));
    std::fs::write(
        &config_path,
        format!(
            r#"[server]
bind = "127.0.0.1:{port}"

[server.admin]

[server.pool]
usage_refresh_seconds = 60

[providers.claude]
kind = "anthropic"
base_url = "{}"
auth = "claude_oauth"

[[providers.claude.accounts]]
name = "a"
credentials = '{}'

[[providers.claude.accounts]]
name = "b"
credentials = '{}'
"#,
            upstream.uri(),
            a.display(),
            b.display(),
        ),
    )
    .unwrap();
    let config = config_path.to_str().unwrap();
    let path = "/providers/claude/accounts/b";

    let gateway = run_gateway(&home, config);
    wait_for("the first poll of both accounts", async || {
        let seen = tokens_seen(&upstream).await;
        seen.iter().any(|t| t == "Bearer token-a") && seen.iter().any(|t| t == "Bearer token-b")
    })
    .await;

    let (ok, reply) = admin(&home, config, "PATCH", path, r#"{"disabled":true}"#);
    assert!(ok, "{reply}");
    assert!(std::fs::read_to_string(&config_path)
        .unwrap()
        .contains("disabled = true"));
    wait_for("the reload", async || {
        pool_disabled(&home, config) == Some(vec![("a".into(), false), ("b".into(), true)])
    })
    .await;
    let (ok, reply) = admin(&home, config, "POST", "/accounts/claude/b/refresh", "{}");
    assert!(!ok && reply.contains("stopped"), "{reply}");

    drop(gateway);
    upstream.reset().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&upstream)
        .await;
    let gateway = run_gateway(&home, config);
    wait_for("the poll after restart", async || {
        !tokens_seen(&upstream).await.is_empty()
    })
    .await;
    // Accounts are polled one after another; give the second one time to show.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let _ = pool_disabled(&home, config);
    let seen = tokens_seen(&upstream).await;
    assert!(seen.iter().all(|t| t == "Bearer token-a"), "{seen:?}");

    let (ok, reply) = admin(&home, config, "PATCH", path, r#"{"disabled":false}"#);
    assert!(ok, "{reply}");
    assert!(!std::fs::read_to_string(&config_path)
        .unwrap()
        .contains("disabled"));
    let (ok, reply) = admin(
        &home,
        config,
        "PATCH",
        "/providers/claude/accounts/nobody",
        r#"{"disabled":true}"#,
    );
    assert!(!ok && reply.contains("404"), "{reply}");
    drop(gateway);
    let _ = std::fs::remove_dir_all(home);
}
