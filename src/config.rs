//! `~/.config/tower/config.toml`, overridden per repo by `<cwd>/.tower.toml`.
//!
//! ```toml
//! [lead]
//! argv = ["claude", "--append-system-prompt", "{role}"]
//!
//! [workers.default]
//! argv = ["claude", "--append-system-prompt", "{role}", "{task}"]
//!
//! [workers.reviewer]          # `tower spawn reviewer ...` uses this one
//! argv = ["codex", "{task}"]
//! ```
//!
//! Placeholders: {role} (the role prompt text), {task}, {crew}, {seat}, {lead}.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct Seat {
    pub argv: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
struct File {
    lead: Option<Seat>,
    #[serde(default)]
    workers: HashMap<String, Seat>,
}

#[derive(Debug)]
pub struct Config {
    pub lead: Seat,
    workers: HashMap<String, Seat>,
}

impl Config {
    pub fn load(cwd: &Path) -> Result<Self> {
        let mut cfg = Config {
            lead: Seat { argv: strs(&["claude", "--append-system-prompt", "{role}"]) },
            workers: HashMap::from([(
                "default".to_owned(),
                Seat { argv: strs(&["claude", "--append-system-prompt", "{role}", "{task}"]) },
            )]),
        };
        let home = std::env::var("HOME").unwrap_or_default();
        let xdg = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config"));
        for path in [Path::new(&xdg).join("tower/config.toml"), cwd.join(".tower.toml")] {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let f: File = toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
                if let Some(lead) = f.lead {
                    cfg.lead = lead;
                }
                cfg.workers.extend(f.workers);
            }
        }
        Ok(cfg)
    }

    /// The worker config for a seat: by its name, then by its kind prefix
    /// (`reviewer-2` → `reviewer`), then `default`.
    pub fn worker(&self, seat: &str) -> &Seat {
        let kind = seat.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-');
        self.workers
            .get(seat)
            .or_else(|| self.workers.get(kind))
            .unwrap_or_else(|| &self.workers["default"])
    }
}

pub fn expand(argv: &[String], vars: &[(&str, &str)]) -> Vec<String> {
    argv.iter()
        .map(|a| vars.iter().fold(a.clone(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v)))
        .collect()
}

fn strs(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| s.to_string()).collect()
}
