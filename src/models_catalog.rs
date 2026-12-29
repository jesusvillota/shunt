//! Live model lists for the CLI platforms the operator dispatches work to.
//!
//! Queried fresh on every call, never compiled in: `codex debug models`,
//! `opencode models`, and for `agy` the `[[models]]` the gateway serves as
//! `…-via-antigravity` whose upstream model `agy models` still lists. These
//! shell out, so call them from `shunt model-prefs` or `shunt models` (a normal login
//! shell), not from the launchd daemon whose `PATH` is minimal.

use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::Value;

pub const PLATFORMS: [&str; 3] = ["codex", "opencode", "agy"];
pub const RANKER_PLATFORMS: [&str; 4] = ["claude", "codex", "opencode", "agy"];
const TIMEOUT: Duration = Duration::from_secs(30);
const AGY_SUFFIX: &str = "-via-antigravity";

/// A ranker model and the effort levels its CLI exposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankerModel {
    pub id: String,
    pub efforts: Vec<String>,
}

/// Reuse the live catalog; retain Codex's per-model effort metadata.
pub fn fetch_ranker(platform: &str, config: Option<&Path>) -> Result<Vec<RankerModel>, String> {
    if platform == "codex" {
        return parse_codex_ranker(&run(&["codex", "debug", "models"])?);
    }
    let ids = if platform == "claude" {
        // Claude aliases track the latest release; it has no model-list command.
        vec!["sonnet".into(), "opus".into(), "haiku".into()]
    } else {
        fetch(platform, config)?
    };
    Ok(ids
        .into_iter()
        .map(|id| RankerModel {
            id,
            efforts: if platform == "opencode" {
                Vec::new() // No effort flag in `opencode run --help`.
            } else {
                ["low", "medium", "high", "xhigh", "max"]
                    .map(String::from)
                    .to_vec()
            },
        })
        .collect())
}

pub fn parse_codex_ranker(text: &str) -> Result<Vec<RankerModel>, String> {
    let raw: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let list = raw["models"].as_array().ok_or("models must be an array")?;
    Ok(list
        .iter()
        .filter(|m| m["visibility"] != "hide")
        .filter_map(|m| {
            Some(RankerModel {
                id: m["slug"].as_str()?.into(),
                efforts: m["supported_reasoning_levels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|level| level["effort"].as_str().map(String::from))
                    .collect(),
            })
        })
        .collect())
}

/// One platform's catalog with each model's resolved on/off state, or the
/// reason the live list could not be read.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PlatformModels {
    pub models: Vec<crate::models_prefs::Resolved>,
    pub error: Option<String>,
}

pub fn collect(
    platform: &str,
    prefs: &crate::models_prefs::ModelPrefs,
    config: Option<&Path>,
) -> PlatformModels {
    match fetch(platform, config) {
        Ok(ids) => PlatformModels {
            models: prefs.resolve(platform, &ids),
            error: None,
        },
        Err(error) => PlatformModels {
            models: Vec::new(),
            error: Some(error),
        },
    }
}

/// `shunt models`: the JSON contract (`--json`) read by the `goal` tool, or a
/// plain list. Every model is listed with `active`; a consumer hides the
/// inactive ones only while `filter` is true.
pub fn report(platform: Option<&str>, config: Option<&Path>, json: bool) -> Result<String, String> {
    let prefs = crate::models_prefs::load();
    let platforms: Vec<&str> = match platform {
        Some(p) if PLATFORMS.contains(&p) => vec![p],
        Some(p) => {
            return Err(format!(
                "unknown platform '{p}'; use one of {}",
                PLATFORMS.join(", ")
            ))
        }
        None => PLATFORMS.to_vec(),
    };
    let collected: Vec<_> = platforms
        .iter()
        .map(|p| (*p, collect(p, &prefs, config)))
        .collect();
    if json {
        let platforms: serde_json::Map<_, _> = collected
            .into_iter()
            .map(|(p, c)| (p.to_string(), serde_json::to_value(c).unwrap_or_default()))
            .collect();
        return Ok(format!(
            "{}\n",
            serde_json::json!({"filter": prefs.filter, "platforms": platforms})
        ));
    }
    let mut out = format!("filter: {}\n", if prefs.filter { "on" } else { "off" });
    for (p, c) in collected {
        out.push_str(&format!("{p}:\n"));
        if let Some(error) = c.error {
            out.push_str(&format!(
                "  unavailable: {}\n",
                error.replace(['\n', '\r'], " ")
            ));
        }
        for m in c.models {
            let rank = m.rank.map_or_else(String::new, |rank| format!("#{rank} "));
            out.push_str(&format!(
                "  {rank}[{}] {}\n",
                if m.active { "on " } else { "off" },
                m.id
            ));
        }
    }
    Ok(out)
}

pub fn fetch(platform: &str, config: Option<&Path>) -> Result<Vec<String>, String> {
    match platform {
        "codex" => parse_codex(&run(&["codex", "debug", "models"])?),
        "opencode" => Ok(parse_opencode(&run(&["opencode", "models"])?)),
        "agy" => {
            // `Config::load` logs through tracing to stderr, which a program
            // calling `shunt model-prefs` reads for the error line.
            let config = tracing::subscriber::with_default(
                tracing::subscriber::NoSubscriber::default(),
                || crate::config::Config::load(config),
            )
            .map_err(|e| e.to_string())?;
            let ids = agy_ids(config.models.iter().map(|m| m.id.as_str()));
            // ponytail: checks the default `agy` login only; a pooled account
            // with a different catalog is not consulted.
            match run(&["agy", "models"]) {
                Ok(catalog) => Ok(served_agy_ids(ids, &config.routes, &catalog)),
                // An unreachable catalog must not hide every configured model.
                Err(_) => Ok(ids),
            }
        }
        other => Err(format!("unknown platform '{other}'")),
    }
}

/// Visible model slugs from `codex debug models`.
pub fn parse_codex(text: &str) -> Result<Vec<String>, String> {
    let raw: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let list = raw["models"].as_array().ok_or("models must be an array")?;
    Ok(list
        .iter()
        .filter(|m| m["visibility"] != "hide")
        .filter_map(|m| m["slug"].as_str().map(String::from))
        .collect())
}

/// `opencode/*` lines of `opencode models`; other lines are notices or other
/// providers.
pub fn parse_opencode(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| l.starts_with("opencode/"))
        .map(String::from)
        .collect()
}

/// Configured model ids routed through the pooled Antigravity backend.
pub fn agy_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    ids.filter(|id| id.ends_with(AGY_SUFFIX))
        .map(String::from)
        .collect()
}

/// Drop configured ids whose routed upstream model the live `agy models`
/// catalog no longer lists: the backend answers those with `404 Requested
/// entity was not found`. Ids without an exact route, and an empty catalog,
/// are kept, since neither proves the model is gone.
pub fn served_agy_ids(
    ids: Vec<String>,
    routes: &[crate::config::RouteConfig],
    catalog: &str,
) -> Vec<String> {
    let models = crate::adapters::antigravity::models::parse_models(catalog);
    if models.is_empty() {
        return ids;
    }
    // A route may name a catalog row (`gemini-3.8-flash-high`) or a bare
    // model shunt fills the effort in for (`gemini-3.8-flash`).
    let served = |upstream: &str| {
        models.contains_key(upstream)
            || catalog
                .lines()
                .any(|line| line.split_whitespace().next() == Some(upstream))
    };
    ids.into_iter()
        .filter(|id| {
            routes
                .iter()
                .find(|route| &route.model == id)
                .and_then(|route| route.upstream_model.as_deref())
                .is_none_or(served)
        })
        .collect()
}

fn run(argv: &[&str]) -> Result<String, String> {
    let mut child = Command::new(argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run {}: {e}", argv[0]))?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    // Drain on a thread so a full pipe cannot block the child while we poll.
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} timed out", argv[0]));
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let bytes = reader.join().map_err(|_| "reader thread panicked")?;
    if !status.success() {
        return Err(format!("{} exited with {status}", argv[0]));
    }
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranker_catalog_keeps_each_models_supported_efforts() {
        let models = parse_codex_ranker(r#"{"models":[{"slug":"gpt-6-sol","supported_reasoning_levels":[{"effort":"low"},{"effort":"high"}]},{"slug":"hidden","visibility":"hide"},{"slug":"plain"}]}"#).unwrap();
        assert_eq!(
            models,
            vec![
                RankerModel {
                    id: "gpt-6-sol".into(),
                    efforts: vec!["low".into(), "high".into()]
                },
                RankerModel {
                    id: "plain".into(),
                    efforts: vec![]
                },
            ]
        );
        assert!(parse_codex_ranker("{}").is_err());
    }

    #[test]
    fn codex_keeps_visible_slugs() {
        let text = r#"{"models":[{"slug":"gpt-6.1-sol"},{"slug":"old","visibility":"hide"},{"slug":"gpt-6.1-luna","visibility":"list"}]}"#;
        assert_eq!(parse_codex(text).unwrap(), ["gpt-6.1-sol", "gpt-6.1-luna"]);
        assert!(parse_codex("{}").is_err());
        assert!(parse_codex("nope").is_err());
    }

    #[test]
    fn opencode_keeps_only_zen_lines() {
        let text = "notice\nopenai/gpt-6-sol\n opencode/big-pickle \nopencode-go/kimi\nopencode/beam-free\n";
        assert_eq!(
            parse_opencode(text),
            ["opencode/big-pickle", "opencode/beam-free"]
        );
    }

    #[test]
    fn agy_drops_ids_the_live_catalog_no_longer_serves() {
        let route = |model: &str, upstream: Option<&str>| crate::config::RouteConfig {
            model: model.into(),
            provider: "antigravity".into(),
            upstream_model: upstream.map(String::from),
            effort: None,
            service_tier: None,
        };
        let routes = [
            route(
                "claude-gemini-3.8-flash-low-via-antigravity",
                Some("gemini-3.8-flash-low"),
            ),
            route(
                "claude-gemini-3.8-flash-via-antigravity",
                Some("gemini-3.8-flash"),
            ),
            route(
                "claude-sonnet-4-6-via-antigravity",
                Some("claude-sonnet-4-6"),
            ),
            route(
                "claude-gemini-3.1-pro-high-via-antigravity",
                Some("gemini-3.1-pro-high"),
            ),
        ];
        let ids: Vec<String> = routes
            .iter()
            .map(|r| r.model.clone())
            .chain(["claude-unrouted-via-antigravity".to_string()])
            .collect();
        let catalog = "gemini-3.8-flash-high\tGemini 3.8 Flash (High)\n\
                       gemini-3.8-flash-low\tGemini 3.8 Flash (Low)\n\
                       claude-sonnet-4-6\tClaude Sonnet 4.6 (Thinking)\n";
        assert_eq!(
            served_agy_ids(ids.clone(), &routes, catalog),
            [
                "claude-gemini-3.8-flash-low-via-antigravity",
                "claude-gemini-3.8-flash-via-antigravity",
                "claude-sonnet-4-6-via-antigravity",
                "claude-unrouted-via-antigravity",
            ]
        );
        assert_eq!(served_agy_ids(ids.clone(), &routes, ""), ids);
    }

    #[test]
    fn agy_keeps_pooled_antigravity_ids() {
        let ids = [
            "claude-gemini-3.8-flash-low-via-antigravity",
            "claude-gpt-5.6-sol-via-codex",
        ];
        assert_eq!(
            agy_ids(ids.into_iter()),
            ["claude-gemini-3.8-flash-low-via-antigravity"]
        );
    }
}
