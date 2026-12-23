//! `shunt model-prefs`: read and change the model on/off list that `goal` and
//! `/delegate-cli` use (`~/.shunt/models.json`), as JSON for other programs.

use std::{path::Path, time::SystemTime};

use serde_json::{json, Map, Value};

use crate::{
    models_catalog::{self, PLATFORMS, RANKER_PLATFORMS},
    models_prefs::{self, Ranker},
    opencode_status,
};

fn platform_of(name: &str, known: &[&'static str]) -> Result<&'static str, String> {
    known
        .iter()
        .find(|p| **p == name)
        .copied()
        .ok_or_else(|| format!("unknown platform '{name}'; use one of {}", known.join(", ")))
}

fn save(prefs: &models_prefs::ModelPrefs) -> Result<(), String> {
    models_prefs::save(prefs).map_err(|e| format!("{e:#}"))
}

/// Everything the on/off screen shows.
pub fn show(config: Option<&Path>) -> Result<Value, String> {
    let prefs = models_prefs::load();
    // One thread per platform, so a slow CLI does not add up with the others.
    let platforms: Map<String, Value> = std::thread::scope(|scope| {
        let jobs = PLATFORMS.map(|p| {
            let prefs = &prefs;
            (
                p,
                scope.spawn(move || models_catalog::collect(p, prefs, config)),
            )
        });
        jobs.into_iter()
            .map(|(p, job)| {
                let value = job.join().map_or_else(
                    |_| json!({"models": [], "error": "listing failed"}),
                    |c| serde_json::to_value(c).unwrap_or_default(),
                );
                (p.to_string(), value)
            })
            .collect()
    });
    let (status, status_error) = match opencode_status::read(SystemTime::now()) {
        Ok(table) => (
            table
                .iter()
                .map(|(id, s)| {
                    let age = opencode_status::age_text(s.age);
                    (
                        id.to_string(),
                        json!({"state": s.state.label(), "age": age}),
                    )
                })
                .collect::<Map<_, _>>(),
            None,
        ),
        Err(error) => (Map::new(), Some(error)),
    };
    Ok(json!({
        "filter": prefs.filter,
        "ranker": {
            "platform": prefs.ranker.platform(),
            "model": prefs.ranker.model(),
            "effort": prefs.ranker.effort(),
        },
        "ranked_at": prefs.opencode_rank.as_ref().map(|r| r.ranked_at.clone()),
        "platforms": platforms,
        "opencode_status": status,
        "opencode_status_error": status_error,
    }))
}

pub fn set_filter(on: bool) -> Result<Value, String> {
    let mut prefs = models_prefs::load();
    prefs.filter = on;
    save(&prefs)?;
    Ok(json!({"ok": true}))
}

/// Turn one model on or off. A change to the Codex list also moves the Codex
/// route aliases, and `message` then says what moved.
pub fn set_model(
    platform: &str,
    id: &str,
    on: bool,
    config: Option<&Path>,
) -> Result<Value, String> {
    let platform = platform_of(platform, &PLATFORMS)?;
    let ids = models_catalog::fetch(platform, config)?;
    if !ids.iter().any(|known| known == id) {
        return Err(format!("{platform} does not list the model '{id}'"));
    }
    let mut prefs = models_prefs::load();
    prefs.set(platform, &ids, id, on);
    save(&prefs)?;
    let message = if platform == "codex" {
        let report = crate::codex_aliases::sync(config, false)
            .map_err(|e| format!("saved, but Codex aliases not updated: {e:#}"))?;
        let moved = [" -> ", "Codex refused", "could not test"]
            .iter()
            .any(|mark| report.contains(mark));
        moved.then(|| report.trim().replace('\n', "; "))
    } else {
        None
    };
    Ok(json!({"ok": true, "message": message}))
}

/// The models and effort levels one ranker platform offers.
pub fn ranker_models(platform: &str, config: Option<&Path>) -> Result<Value, String> {
    let platform = platform_of(platform, &RANKER_PLATFORMS)?;
    let models: Vec<Value> = models_catalog::fetch_ranker(platform, config)?
        .into_iter()
        .map(|m| json!({"id": m.id, "efforts": m.efforts}))
        .collect();
    Ok(json!({ "models": models }))
}

pub fn set_ranker(
    platform: &str,
    model: Option<String>,
    effort: Option<String>,
) -> Result<Value, String> {
    let platform = platform_of(platform, &RANKER_PLATFORMS)?;
    let mut prefs = models_prefs::load();
    prefs.ranker = Ranker::Selection {
        platform: platform.into(),
        model,
        effort,
    };
    save(&prefs)?;
    Ok(json!({"ok": true}))
}

/// Ask the ranker to order the OpenCode models; the old ranking stays on error.
pub fn rerank(config: Option<&Path>) -> Result<Value, String> {
    let ids = models_catalog::fetch("opencode", config)?;
    let criteria = crate::rerank::default_criteria_path()
        .ok_or_else(|| "no home directory for the criteria file".to_string())?;
    let rank = crate::rerank::run(
        &criteria,
        &models_prefs::load().ranker,
        &ids,
        &crate::rerank::ShellRunner,
        SystemTime::now(),
    )?;
    // Reload: the run is long and the list may have changed meanwhile.
    let mut prefs = models_prefs::load();
    prefs.opencode_rank = Some(rank);
    save(&prefs)?;
    Ok(json!({"ok": true}))
}
