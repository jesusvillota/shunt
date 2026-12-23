//! `shunt admin`: one authenticated call to a running gateway's admin API, so
//! other programs can use it without handling the admin token themselves.

use std::{path::Path, time::Duration};

use anyhow::{bail, Context};

/// Send `method /admin/api{path}` with an optional JSON body and return the
/// reply body. The address and token are found the way `shunt pool` finds them.
pub async fn run(
    method: &str,
    path: &str,
    body: Option<String>,
    config: Option<&Path>,
) -> anyhow::Result<String> {
    if !path.starts_with('/') {
        bail!("the path must start with /");
    }
    let method: reqwest::Method = method
        .to_ascii_uppercase()
        .parse()
        .context("unknown HTTP method")?;
    let token = crate::pool::resolve_token(None)?;
    let base = crate::dashboard::gateway_base_url(config);
    let http = reqwest::Client::builder()
        // A login completion exchanges the code upstream, which can be slow.
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("building HTTP client")?;
    let url = format!("{}/admin/api{path}", base.trim_end_matches('/'));
    let mut request = http
        .request(method, url)
        .header("x-shunt-admin-token", token);
    if let Some(body) = body {
        request = request
            .header("content-type", "application/json")
            .body(body);
    }
    let response = request.send().await.context("gateway unreachable")?;
    let status = response.status();
    let text = response.text().await.context("reading the reply")?;
    if !status.is_success() {
        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(String::from));
        match message {
            Some(message) => bail!("gateway answered {}: {message}", status.as_u16()),
            None => bail!("gateway answered {}", status.as_u16()),
        }
    }
    Ok(text)
}
