//! Thin wrapper over the `hc` (herdr-core) CLI.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::process::Command;

fn hc(args: &[String]) -> Result<String> {
    let out = Command::new("hc")
        .args(args)
        .output()
        .context("running hc (is herdr-core installed and on PATH?)")?;
    if !out.status.success() {
        bail!(
            "hc {} failed: {}{}",
            args.first().map(String::as_str).unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim(),
            String::from_utf8_lossy(&out.stdout).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub struct RunSpec<'a> {
    pub name: &'a str,
    pub cwd: &'a str,
    pub labels: Vec<(String, String)>,
    pub parent: bool,
    pub keep: bool,
    pub argv: Vec<String>,
}

/// Starts a terminal in the background and returns its address.
pub fn run(spec: RunSpec) -> Result<String> {
    let mut args: Vec<String> = vec!["run".into(), "--bg".into(), "--json".into()];
    args.extend(["--name".into(), spec.name.into(), "--cwd".into(), spec.cwd.into()]);
    for (k, v) in &spec.labels {
        args.extend(["--label".into(), format!("{k}={v}")]);
    }
    if !spec.parent {
        args.push("--no-parent".into());
    }
    if spec.keep {
        args.push("--keep".into());
    }
    args.push("--".into());
    args.extend(spec.argv);
    let v: Value = serde_json::from_str(&hc(&args)?).context("parsing hc run output")?;
    v["address"]
        .as_str()
        .map(str::to_owned)
        .context("hc run returned no address")
}

/// Pastes text into a terminal and presses Enter.
pub fn send(address: &str, text: &str) -> Result<()> {
    hc(&["send".into(), address.into(), text.into()]).map(|_| ())
}

/// The terminal as `hc get --json` describes it, or None if it's gone.
pub fn get(address: &str) -> Option<Value> {
    hc(&["get".into(), address.into(), "--json".into()])
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

/// The agent's reported state ("working", "idle", ...), "gone" or "unknown".
pub fn state(address: &str) -> String {
    match get(address) {
        None => "gone".into(),
        Some(v) => v["status"]["state"]
            .as_str()
            .or_else(|| v["status"].as_str())
            .unwrap_or("unknown")
            .to_owned(),
    }
}

/// If the terminal has finished: its exit code and the last lines of its screen.
pub fn died(address: &str) -> Option<String> {
    let v = get(address)?;
    if v["state"].as_str() != Some("finished") {
        return None;
    }
    let code = v["exit_code"].as_i64().map_or("signal".into(), |c| format!("exit {c}"));
    let screen = hc(&["read".into(), address.into()]).unwrap_or_default();
    let tail: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = tail[tail.len().saturating_sub(5)..].join("\n");
    Some(if tail.is_empty() { code } else { format!("{code}\n{tail}") })
}

pub fn kill(address: &str) -> Result<()> {
    hc(&["kill".into(), address.into()]).map(|_| ())
}
