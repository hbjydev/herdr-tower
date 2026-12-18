//! Crew state on disk: `$XDG_STATE_HOME/tower/<crew>/`.
//!
//! - `crew.json`      who's in the crew (lead + seats), written atomically
//! - `chat.jsonl`     the desk transcript (human ⇄ lead only), append-only
//! - `decisions/*.json` one file per decision card
//!
//! The desk mod only reads these and watches the folder; every write goes
//! through this CLI.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn root() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_STATE_HOME") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => PathBuf::from(std::env::var("HOME").context("HOME unset")?).join(".local/state"),
    };
    let dir = base.join("tower");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeatInfo {
    pub address: String,
    pub cwd: String,
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub started_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Crew {
    pub name: String,
    pub cwd: String,
    pub lead: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// The project this crew works on (`projects/<pid>`), where its strips live.
    /// Missing in crews from before strips; filled in on first use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default)]
    pub seats: BTreeMap<String, SeatInfo>,
    pub created_at: u64,
    /// Bumped on every chat line or decision, so the desk can pick the busiest crew.
    pub updated_at: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChatLine {
    pub ts: u64,
    /// "human", "lead" or "system".
    pub from: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Decision {
    pub id: String,
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub options: Vec<String>,
    pub asked_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<u64>,
}

pub struct Store {
    pub dir: PathBuf,
}

/// Crew names double as hc terminal-name prefixes: keep them short and plain.
pub fn slug(s: &str) -> String {
    let mut out: String = s
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    out = out.trim_matches('-').to_owned();
    out.truncate(20);
    if out.is_empty() { "crew".into() } else { out }
}

impl Store {
    pub fn open(crew: &str) -> Result<Self> {
        Self::open_in(&root()?, crew)
    }

    pub fn open_in(root: &Path, crew: &str) -> Result<Self> {
        let dir = root.join(crew);
        if !dir.join("crew.json").exists() {
            bail!("no crew named {crew:?} (see `tower ls`)");
        }
        Ok(Store { dir })
    }

    pub fn create(crew: &Crew) -> Result<Self> {
        let dir = root()?.join(&crew.name);
        if dir.join("crew.json").exists() {
            bail!("crew {:?} already exists (`tower down {}` first, or pick --name)", crew.name, crew.name);
        }
        fs::create_dir_all(dir.join("decisions"))?;
        let s = Store { dir };
        s.write_crew(crew)?;
        Ok(s)
    }

    pub fn crew(&self) -> Result<Crew> {
        let text = fs::read_to_string(self.dir.join("crew.json"))?;
        Ok(serde_json::from_str(&text)?)
    }

    fn write_crew(&self, crew: &Crew) -> Result<()> {
        let tmp = self.dir.join(".crew.json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(crew)?)?;
        fs::rename(tmp, self.dir.join("crew.json"))?;
        Ok(())
    }

    /// Read-modify-write crew.json under a lock file.
    pub fn update<T>(&self, f: impl FnOnce(&mut Crew) -> Result<T>) -> Result<T> {
        let _lock = Lock::take(self.dir.join(".lock"))?;
        let mut crew = self.crew()?;
        let out = f(&mut crew)?;
        crew.updated_at = now();
        self.write_crew(&crew)?;
        Ok(out)
    }

    pub fn chat(&self, from: &str, text: &str, decision: Option<String>) -> Result<()> {
        let line = serde_json::to_string(&ChatLine { ts: now(), from: from.into(), text: text.into(), decision })?;
        let mut f = OpenOptions::new().create(true).append(true).open(self.dir.join("chat.jsonl"))?;
        // One write per line: O_APPEND keeps concurrent writers from interleaving.
        f.write_all(format!("{line}\n").as_bytes())?;
        self.update(|_| Ok(()))
    }

    pub fn ask(&self, question: &str, why: Option<String>, options: Vec<String>) -> Result<String> {
        let dir = self.dir.join("decisions");
        fs::create_dir_all(&dir)?;
        let mut n = fs::read_dir(&dir)?.count() + 1;
        loop {
            let id = format!("d{n}");
            let d = Decision { id: id.clone(), question: question.into(), why: why.clone(), options: options.clone(), asked_at: now(), answer: None, answered_at: None };
            match OpenOptions::new().write(true).create_new(true).open(dir.join(format!("{id}.json"))) {
                Ok(mut f) => {
                    f.write_all(serde_json::to_string_pretty(&d)?.as_bytes())?;
                    self.update(|_| Ok(()))?;
                    return Ok(id);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }

    pub fn answer(&self, id: &str, answer: &str) -> Result<Decision> {
        let path = self.dir.join("decisions").join(format!("{id}.json"));
        let _lock = Lock::take(self.dir.join(".lock-decisions"))?;
        let mut d: Decision = serde_json::from_str(&fs::read_to_string(&path).with_context(|| format!("no decision {id}"))?)?;
        if d.answer.is_some() {
            bail!("decision {id} is already answered");
        }
        d.answer = Some(answer.into());
        d.answered_at = Some(now());
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&d)?)?;
        fs::rename(tmp, &path)?;
        Ok(d)
    }

    pub fn remove(self) -> Result<()> {
        fs::remove_dir_all(&self.dir)?;
        Ok(())
    }
}

/// `tower root/projects` holds per-project state; it is never a crew.
pub const PROJECTS_DIR: &str = "projects";

/// Writes `body` to `path` via a temp file and rename, so readers never see half a file.
fn write_atomic(path: &Path, body: &str) -> Result<()> {
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.tmp"));
    fs::write(&tmp, body)?;
    fs::rename(tmp, path)?;
    Ok(())
}

/// The folder a project is keyed by: the repo's main checkout (so worktrees
/// share it), or outside git, the canonical folder itself.
pub fn project_path(dir: &Path) -> Result<PathBuf> {
    let dir = dir.canonicalize().with_context(|| format!("resolving {}", dir.display()))?;
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(&dir)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .stderr(std::process::Stdio::null())
        .output();
    if let Ok(o) = out
        && o.status.success()
    {
        let common = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
        if let Some(main) = common.parent()
            && let Ok(main) = main.canonicalize()
        {
            return Ok(main);
        }
    }
    Ok(dir)
}

/// `<slug(basename)>-<first 8 hex of sha256(path)>`.
pub fn project_id(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(path.to_string_lossy().as_bytes());
    let hex: String = hash.iter().take(4).map(|b| format!("{b:02x}")).collect();
    let base = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    format!("{}-{hex}", slug(&base))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bay {
    Pending,
    Active,
    Hold,
    Handoff,
    Cleared,
}

impl Bay {
    pub const ALL: [Bay; 5] = [Bay::Pending, Bay::Active, Bay::Hold, Bay::Handoff, Bay::Cleared];

    pub fn as_str(self) -> &'static str {
        match self {
            Bay::Pending => "pending",
            Bay::Active => "active",
            Bay::Hold => "hold",
            Bay::Handoff => "handoff",
            Bay::Cleared => "cleared",
        }
    }
}

impl std::fmt::Display for Bay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(self.as_str())
    }
}

impl std::str::FromStr for Bay {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        let s = s.trim().to_ascii_lowercase();
        Bay::ALL
            .into_iter()
            .find(|b| b.as_str() == s)
            .with_context(|| format!("no bay {s:?} (pending, active, hold, handoff, cleared)"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub ts: u64,
    pub by: String,
    /// Only on entries that moved the strip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bay: Option<Bay>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Strip {
    pub id: String,
    pub title: String,
    pub brief: String,
    pub done_when: Option<String>,
    pub bay: Bay,
    pub seat: Option<String>,
    pub crew: Option<String>,
    pub created_by: String,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub log: Vec<LogEntry>,
}

impl Strip {
    /// Appends a log entry and bumps `updated_at`; a `Some(bay)` also moves the strip.
    pub fn log(&mut self, by: &str, bay: Option<Bay>, text: &str) {
        let ts = now();
        if let Some(b) = bay {
            self.bay = b;
        }
        self.updated_at = ts;
        self.log.push(LogEntry { ts, by: by.into(), bay, text: text.into() });
    }
}

/// "S3", "s3" or "3" → "S3".
pub fn strip_id(s: &str) -> Result<String> {
    let n = s.trim().trim_start_matches(['S', 's']);
    match n.parse::<u64>() {
        Ok(n) if n > 0 => Ok(format!("S{n}")),
        _ => bail!("{s:?} isn't a strip id (like S3)"),
    }
}

fn strip_num(id: &str) -> u64 {
    id.trim_start_matches('S').parse().unwrap_or(0)
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub id: String,
    pub path: String,
    pub created_at: u64,
}

/// `tower root/projects/<pid>/`: state that outlives a crew.
pub struct Project {
    pub id: String,
    pub dir: PathBuf,
}

impl Project {
    /// Opens (creating on first use) the project for a main-checkout path.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_in(&root()?, path)
    }

    pub fn open_in(root: &Path, path: &Path) -> Result<Self> {
        let id = project_id(path);
        let dir = root.join(PROJECTS_DIR).join(&id);
        fs::create_dir_all(dir.join("strips"))?;
        let info = dir.join("project.json");
        if !info.exists() {
            let p = ProjectInfo { id: id.clone(), path: path.to_string_lossy().into_owned(), created_at: now() };
            write_atomic(&info, &serde_json::to_string_pretty(&p)?)?;
        }
        Ok(Project { id, dir })
    }

    fn strip_path(&self, id: &str) -> PathBuf {
        self.dir.join("strips").join(format!("{id}.json"))
    }

    /// Files a new strip in `pending` under the next free id.
    pub fn new_strip(&self, title: &str, brief: &str, done_when: Option<String>, by: &str) -> Result<Strip> {
        let dir = self.dir.join("strips");
        let mut n = self.strips()?.iter().map(|s| strip_num(&s.id)).max().unwrap_or(0) + 1;
        loop {
            let id = format!("S{n}");
            let ts = now();
            let s = Strip {
                id: id.clone(),
                title: title.into(),
                brief: brief.into(),
                done_when: done_when.clone(),
                bay: Bay::Pending,
                seat: None,
                crew: None,
                created_by: by.into(),
                created_at: ts,
                updated_at: ts,
                log: vec![LogEntry { ts, by: by.into(), bay: Some(Bay::Pending), text: "created".into() }],
            };
            // Write the whole strip to a private temp file, then claim the id by
            // hard-linking it into place: like create_new, linking fails if the
            // id is taken, and a watcher never sees a half-written strip.
            let tmp = dir.join(format!(".new-{}-{n}.tmp", std::process::id()));
            fs::write(&tmp, serde_json::to_string_pretty(&s)?)?;
            let claimed = fs::hard_link(&tmp, self.strip_path(&id));
            let _ = fs::remove_file(&tmp);
            match claimed {
                Ok(()) => return Ok(s),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }

    pub fn strip(&self, id: &str) -> Result<Strip> {
        let text = fs::read_to_string(self.strip_path(id)).with_context(|| format!("no strip {id} in project {}", self.id))?;
        serde_json::from_str(&text).with_context(|| format!("reading strip {id}"))
    }

    /// Read-modify-write one strip under the project's strip lock.
    pub fn update_strip(&self, id: &str, f: impl FnOnce(&mut Strip) -> Result<()>) -> Result<Strip> {
        let _lock = Lock::take(self.dir.join(".lock-strips"))?;
        let mut s = self.strip(id)?;
        f(&mut s)?;
        write_atomic(&self.strip_path(id), &serde_json::to_string_pretty(&s)?)?;
        Ok(s)
    }

    /// Every strip, by id. Unreadable files (e.g. one mid-creation) are skipped.
    pub fn strips(&self) -> Result<Vec<Strip>> {
        let mut out: Vec<Strip> = fs::read_dir(self.dir.join("strips"))?
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with('S'))
            .filter_map(|e| fs::read_to_string(e.path()).ok())
            .filter_map(|t| serde_json::from_str(&t).ok())
            .collect();
        out.sort_by_key(|s: &Strip| strip_num(&s.id));
        Ok(out)
    }
}

pub fn crews() -> Result<Vec<Crew>> {
    crews_in(&root()?)
}

/// Every crew under `root`, busiest first. `projects/` has no crew.json, so it's skipped.
pub fn crews_in(root: &Path) -> Result<Vec<Crew>> {
    let mut out = vec![];
    for e in fs::read_dir(root)? {
        let p = e?.path().join("crew.json");
        if let Ok(text) = fs::read_to_string(&p)
            && let Ok(c) = serde_json::from_str::<Crew>(&text)
        {
            out.push(c);
        }
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
    Ok(out)
}

struct Lock(PathBuf);

impl Lock {
    fn take(path: PathBuf) -> Result<Self> {
        for _ in 0..200 {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Ok(Lock(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // A lock older than 10s belongs to a crashed writer.
                    let stale = fs::metadata(&path).and_then(|m| m.modified()).map(|t| t.elapsed().unwrap_or_default() > Duration::from_secs(10)).unwrap_or(false);
                    if stale {
                        let _ = fs::remove_file(&path);
                    } else {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        bail!("timed out waiting for {}", path.display())
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tower-test-{}-{name}-{}", std::process::id(), now()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?} failed");
    }

    #[test]
    fn project_id_shape() {
        let id = project_id(Path::new("/home/x/My Repo"));
        let (base, hash) = id.rsplit_once('-').unwrap();
        assert_eq!(base, "my-repo");
        assert_eq!(hash.len(), 8);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(id, project_id(Path::new("/home/x/My Repo")));
        assert_ne!(id, project_id(Path::new("/home/y/My Repo")));
    }

    #[test]
    fn project_id_matches_sha256_of_path() {
        // sha256("/a/b") = 5b3d2ff3…, so the id is fixed for all time.
        use sha2::{Digest, Sha256};
        let full: String = Sha256::digest(b"/a/b").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(project_id(Path::new("/a/b")), format!("b-{}", &full[..8]));
    }

    #[test]
    fn project_path_outside_git_is_the_canonical_dir() {
        let d = tmp("nogit");
        fs::create_dir_all(d.join("sub")).unwrap();
        // GIT_CEILING_DIRECTORIES isn't needed: temp_dir isn't inside a repo in CI,
        // but guard anyway by checking the result is the dir or a real repo root.
        let p = project_path(&d.join("sub/../sub")).unwrap();
        if !p.join(".git").exists() {
            assert_eq!(p, d.join("sub"));
        }
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn worktree_resolves_to_main_checkout() {
        let d = tmp("wt");
        let repo = d.join("repo");
        fs::create_dir_all(repo.join("src")).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&repo, &["worktree", "add", "-q", "-b", "side", d.join("side").to_str().unwrap()]);

        let main = project_path(&repo).unwrap();
        assert_eq!(main, repo);
        assert_eq!(project_path(&repo.join("src")).unwrap(), repo);
        assert_eq!(project_path(&d.join("side")).unwrap(), repo);
        assert_eq!(project_id(&project_path(&d.join("side")).unwrap()), project_id(&main));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn strip_ids_allocate_in_order_and_skip_taken() {
        let root = tmp("ids");
        let p = Project::open_in(&root, Path::new("/x/proj")).unwrap();
        assert!(p.dir.join("project.json").exists());
        let a = p.new_strip("one", "", None, "lead").unwrap();
        let b = p.new_strip("two", "b", Some("done".into()), "human").unwrap();
        assert_eq!((a.id.as_str(), b.id.as_str()), ("S1", "S2"));
        // A gap (or a racing writer's claim) is never reused or clobbered.
        fs::write(p.dir.join("strips/S7.json"), "").unwrap();
        fs::write(p.dir.join("strips/S3.json"), "").unwrap();
        assert_eq!(p.new_strip("three", "", None, "lead").unwrap().id, "S4");
        fs::remove_file(p.dir.join("strips/S7.json")).unwrap();
        let c = p.new_strip("four", "", None, "lead").unwrap();
        assert_eq!(c.id, "S5");
        let ids: Vec<_> = p.strips().unwrap().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["S1", "S2", "S4", "S5"]);
        assert_eq!(p.strip("S2").unwrap().done_when.as_deref(), Some("done"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn strip_json_matches_spec() {
        let root = tmp("json");
        let p = Project::open_in(&root, Path::new("/x/proj")).unwrap();
        let s = p.new_strip("t", "b", None, "lead").unwrap();
        let s = p
            .update_strip(&s.id, |s| {
                s.log("impl", Some(Bay::Hold), "blocked on d3");
                s.log("impl", None, "note");
                Ok(())
            })
            .unwrap();
        let v: serde_json::Value = serde_json::to_value(&s).unwrap();
        assert_eq!(v["bay"], "hold");
        assert!(v["seat"].is_null() && v["crew"].is_null() && v["done_when"].is_null());
        assert_eq!(v["log"][0]["bay"], "pending");
        assert_eq!(v["log"][1]["bay"], "hold");
        assert!(v["log"][2].get("bay").is_none());
        for k in ["id", "title", "brief", "done_when", "bay", "seat", "crew", "created_by", "created_at", "updated_at", "log"] {
            assert!(v.get(k).is_some(), "missing {k}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bay_parsing() {
        for b in Bay::ALL {
            assert_eq!(b.as_str().parse::<Bay>().unwrap(), b);
            assert_eq!(serde_json::to_string(&b).unwrap(), format!("\"{b}\""));
        }
        assert_eq!(" HOLD ".parse::<Bay>().unwrap(), Bay::Hold);
        assert!("done".parse::<Bay>().is_err());
        assert!("".parse::<Bay>().is_err());
    }

    #[test]
    fn strip_id_parsing() {
        assert_eq!(strip_id("S3").unwrap(), "S3");
        assert_eq!(strip_id("s12").unwrap(), "S12");
        assert_eq!(strip_id("7").unwrap(), "S7");
        for bad in ["", "S", "S0", "S-1", "../x", "S3.json", "d3"] {
            assert!(strip_id(bad).is_err(), "{bad:?} parsed");
        }
    }
}
