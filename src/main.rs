//! tower: a lead agent and its crew on herdr-core, with a desk in the Herdr app.

mod config;
mod dash;
mod hc;
mod store;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::io::Read;
use std::path::{Path, PathBuf};
use store::{Bay, Crew, Project, SeatInfo, Store, Strip, now, slug};

const LEAD_ROLE: &str = include_str!("../prompts/lead.md");
const WORKER_ROLE: &str = include_str!("../prompts/worker.md");

#[derive(Parser)]
#[command(name = "tower", version, about = "A Herdr-native lead agent and crew, with a desk you talk to")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start a crew: its lead agent, in a folder
    Up {
        /// Crew name (default: the folder's name)
        #[arg(long)]
        name: Option<String>,
        /// Project folder (default: current directory)
        #[arg(long)]
        cwd: Option<PathBuf>,
        /// Herdr app space id: show the lead in a new tab there instead of hiding it
        #[arg(long)]
        space: Option<String>,
    },
    /// Stop a crew's agents and forget it
    Down { crew: String },
    /// List crews
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Show a crew: lead, seats and their states
    Status {
        #[arg(long)]
        crew: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// [desk] Send the human's message to the lead, verbatim ("-" reads stdin)
    Say {
        #[arg(long)]
        crew: Option<String>,
        text: String,
    },
    /// [desk] Answer a decision card
    Answer {
        #[arg(long)]
        crew: Option<String>,
        id: String,
        answer: String,
    },
    /// [lead] Say something to the human on the desk ("-" reads stdin)
    Reply { text: String },
    /// [lead] Put a decision card on the desk; prints its id and returns at once
    Ask {
        question: String,
        /// A choice (repeatable). Without any, the human answers in free text.
        #[arg(long = "option")]
        options: Vec<String>,
        /// Context the human needs to decide
        #[arg(long)]
        why: Option<String>,
    },
    /// [lead] Start a worker in a seat with its first task (a strip, a task, or both)
    Spawn {
        seat: String,
        /// The task; with --strip, extra context appended to the strip
        task: Option<String>,
        /// Work this strip: it becomes the task, gets assigned to the seat and goes active
        #[arg(long)]
        strip: Option<String>,
        /// Give the worker its own git worktree and branch (parallel work)
        #[arg(long)]
        worktree: bool,
    },
    /// Strips: the project's tickets (pending → active → hold → handoff → cleared)
    Strip {
        #[command(subcommand)]
        cmd: StripCmd,
        #[arg(long, global = true)]
        crew: Option<String>,
    },
    /// [dashboard] Projects: their crews, strip counts by bay, last activity
    Projects {
        #[arg(long)]
        json: bool,
    },
    /// [dashboard] One project's activity, newest first: strip log, decisions,
    /// seats started and system lines (not the human/lead chat)
    Activity {
        /// Project id (see `tower projects`; default: the cwd's project)
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value_t = 200)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Print the state folder (the desk watches it)
    Root,
    /// Copy the desk, home and strip-dialog mods into the Herdr app (`$HERDR_APP_HOME`, else ~/.config/herdr-app).
    /// Herdr refuses mod symlinks that point outside its folder, so it's a copy.
    /// Also installs layouts/tower.json (unless edited) and drops the TRAFFIC block
    /// (tower.js) into mods/atc-side when that exists.
    InstallDesk,
}

#[derive(Subcommand)]
enum StripCmd {
    /// [lead/desk] File a new strip in pending; prints its id
    New {
        title: String,
        /// What to do, files, context (Markdown; "-" reads stdin)
        #[arg(long)]
        brief: Option<String>,
        /// What "done" means (Markdown)
        #[arg(long)]
        done_when: Option<String>,
        /// Who's acting (the desk passes `human`)
        #[arg(long)]
        by: Option<String>,
    },
    /// List strips (cleared ones only with --all or --bay cleared)
    Ls {
        /// Only these bays (repeatable)
        #[arg(long = "bay")]
        bays: Vec<Bay>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show one strip with its log
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Move a strip to another bay
    Move {
        id: String,
        bay: Bay,
        /// Why (goes in the log; say what blocks a hold)
        #[arg(long)]
        why: Option<String>,
        #[arg(long)]
        by: Option<String>,
    },
    /// Add a line to a strip's log
    Note {
        id: String,
        text: String,
        #[arg(long)]
        by: Option<String>,
    },
    /// Assign a strip to a seat in this crew ("-" unassigns)
    Assign {
        id: String,
        seat: String,
        #[arg(long)]
        by: Option<String>,
    },
}

const DESK_FILES: &[(&str, &str)] = &[
    ("main.js", include_str!("../mod/tower-desk/main.js")),
    ("mod.json", include_str!("../mod/tower-desk/mod.json")),
];
const HOME_FILES: &[(&str, &str)] = &[
    ("main.js", include_str!("../mod/tower-home/main.js")),
    ("mod.json", include_str!("../mod/tower-home/mod.json")),
];
const STRIP_FILES: &[(&str, &str)] = &[
    ("main.js", include_str!("../mod/tower-strip/main.js")),
    ("mod.json", include_str!("../mod/tower-strip/mod.json")),
];
/// Modules the tower mods import. Herdr refuses imports (and symlinks) that leave a
/// mod's folder, so each mod gets its own copy (mod/sync-shared.sh does the same in-repo).
const SHARED_FILES: &[(&str, &str)] = &[
    ("ui.js", include_str!("../mod/shared/ui.js")),
    ("board.js", include_str!("../mod/shared/board.js")),
    ("chat.js", include_str!("../mod/shared/chat.js")),
    ("card.js", include_str!("../mod/shared/card.js")),
];
/// The Tower home layout, and where we note what we last wrote to it, so an edited
/// copy is left alone. A dotfile in our own mod folder: Herdr ignores hidden files.
const TOWER_LAYOUT: &str = include_str!("../layouts/tower.json");
const LAYOUT_RECORD: &str = ".layout-shipped.json";

fn main() {
    if let Err(e) = real_main() {
        eprintln!("tower: {e:#}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Up { name, cwd, space } => up(name, cwd, space),
        Cmd::Down { crew } => down(&crew),
        Cmd::Ls { json } => ls(json),
        Cmd::Status { crew, json } => status(&crew_name(crew)?, json),
        Cmd::Say { crew, text } => say(&crew_name(crew)?, &arg_text(text)?),
        Cmd::Answer { crew, id, answer: text } => answer(&crew_name(crew)?, &id, &text),
        Cmd::Reply { text } => Store::open(&crew_name(None)?)?.chat("lead", &arg_text(text)?, None),
        Cmd::Ask { question, options, why } => {
            let id = Store::open(&crew_name(None)?)?.ask(&question, why, options)?;
            println!("{id} is on the desk; the answer will arrive as [tower:decision {id}]");
            Ok(())
        }
        Cmd::Spawn { seat, task, strip, worktree } => spawn(&seat, task, strip, worktree),
        Cmd::Strip { cmd, crew } => strip_cmd(cmd, crew),
        Cmd::Projects { json } => projects(json),
        Cmd::Activity { project, limit, json } => activity(project, limit, json),
        Cmd::Root => {
            println!("{}", store::root()?.display());
            Ok(())
        }
        Cmd::InstallDesk => install_desk(),
    }
}

/// The TRAFFIC block for the ATC sidebar (`atc-side`, a personal clone of sheet-side).
const TRAFFIC_MOD: &str = "atc-side";
const TRAFFIC_JS: &str = include_str!("../mod/traffic/tower.js");
/// What the sidebar needs to use tower.js: (file, text, what it does).
const TRAFFIC_HOOKS: &[(&str, &str, &str)] = &[
    ("agents.js", "export function mark(", "export `mark`"),
    ("agents.js", "export const ink ", "export `ink`"),
    ("agents.js", "towerCrewOf", "leave crew terminals out of the general list"),
    ("main.js", "new TowerTraffic(", "create TowerTraffic next to AgentList"),
    ("main.js", "this.tower.rows(", "put this.tower.rows(t) above the agent rows"),
];

fn install_desk() -> Result<()> {
    let app = match std::env::var_os("HERDR_APP_HOME") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => PathBuf::from(std::env::var("HOME")?).join(".config/herdr-app"),
    };
    for (name, files, what) in [("tower-desk", DESK_FILES, "desk"), ("tower-home", HOME_FILES, "home"), ("tower-strip", STRIP_FILES, "strip dialog")] {
        let dir = app.join("mods").join(name);
        if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
            std::fs::remove_file(&dir)?;
        }
        std::fs::create_dir_all(&dir)?;
        for (file, body) in files.iter().chain(SHARED_FILES) {
            write_if_changed(&dir.join(file), body)?;
        }
        println!("{what} installed in {}", dir.display());
        herdr_check(&dir)?;
    }
    install_layout(&app)?;

    let side = app.join("mods").join(TRAFFIC_MOD);
    if !side.is_dir() {
        println!("no mods/{TRAFFIC_MOD}; skipped the TRAFFIC block");
        return Ok(());
    }
    write_if_changed(&side.join("tower.js"), TRAFFIC_JS)?;
    println!("TRAFFIC block installed in {}", side.join("tower.js").display());
    let missing: Vec<String> = TRAFFIC_HOOKS
        .iter()
        .filter(|(file, needle, _)| !std::fs::read_to_string(side.join(file)).unwrap_or_default().contains(needle))
        .map(|(file, _, what)| format!("  {file}: {what}"))
        .collect();
    if !missing.is_empty() {
        eprintln!("tower: {TRAFFIC_MOD} doesn't use tower.js yet; it still needs:\n{}", missing.join("\n"));
    }
    herdr_check(&side)
}

/// layouts/tower.json: written when absent, or when it still holds what we last
/// wrote (so updates land); left alone once the person has edited it.
fn install_layout(app: &Path) -> Result<()> {
    let path = app.join("layouts/tower.json");
    let record = app.join("mods/tower-home").join(LAYOUT_RECORD);
    let current = std::fs::read_to_string(&path).ok();
    let shipped = std::fs::read_to_string(&record).ok();
    let ours = match current.as_deref() {
        None => true,
        Some(c) => c == TOWER_LAYOUT || shipped.as_deref() == Some(c),
    };
    if !ours {
        eprintln!("tower: {} was edited; left it alone (delete it to get the new one)", path.display());
        return Ok(());
    }
    std::fs::create_dir_all(app.join("layouts"))?;
    write_if_changed(&path, TOWER_LAYOUT)?;
    write_if_changed(&record, TOWER_LAYOUT)?;
    println!("layout installed in {} (palette: Tower home)", path.display());
    Ok(())
}

/// Only write what changed: every save reloads the mod in the running app.
fn write_if_changed(path: &Path, body: &str) -> Result<()> {
    if std::fs::read_to_string(path).ok().as_deref() != Some(body) {
        std::fs::write(path, body).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

fn herdr_check(dir: &Path) -> Result<()> {
    match std::process::Command::new("herdr-app").arg("check").arg(dir).output() {
        Ok(o) if o.status.success() => println!("herdr-app check passed: {}", dir.display()),
        Ok(o) => bail!("herdr-app check failed for {}:\n{}", dir.display(), String::from_utf8_lossy(&o.stderr).trim()),
        Err(_) => eprintln!("tower: herdr-app not on PATH; run `herdr-app check {}` yourself", dir.display()),
    }
    Ok(())
}

/// --crew, else $TOWER_CREW (set in every lead and worker), else the only crew.
fn crew_name(flag: Option<String>) -> Result<String> {
    if let Some(c) = flag.or_else(|| std::env::var("TOWER_CREW").ok().filter(|s| !s.is_empty())) {
        return Ok(c);
    }
    match store::crews()?.as_slice() {
        [only] => Ok(only.name.clone()),
        [] => bail!("no crews yet; start one with `tower up`"),
        _ => bail!("several crews; pass --crew (see `tower ls`)"),
    }
}

fn arg_text(text: String) -> Result<String> {
    if text != "-" {
        return Ok(text);
    }
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s)?;
    Ok(s.trim_end().to_owned())
}

/// Runs argv with TOWER_* and the user's PATH in its environment.
fn with_env(env: &[(&str, &str)], argv: Vec<String>) -> Vec<String> {
    let mut out = vec!["env".to_owned(), format!("PATH={}", user_path())];
    out.extend(env.iter().map(|(k, v)| format!("{k}={v}")));
    out.extend(argv);
    out
}

/// The PATH an interactive login shell gets, ahead of ours. The Herdr app runs
/// with a bare system PATH, so tools from mise, brew, ~/.local/bin and the like
/// (claude among them) aren't found by what it starts.
fn user_path() -> &'static str {
    static PATH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let ours = std::env::var("PATH").unwrap_or_default();
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let theirs = shell_path(&shell).unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        theirs
            .split(':')
            .chain(ours.split(':'))
            .filter(|p| !p.is_empty() && seen.insert(*p))
            .collect::<Vec<_>>()
            .join(":")
    })
}

fn shell_path(shell: &str) -> Option<String> {
    use std::process::{Command, Stdio};
    const MARK: &str = "__TOWER_PATH__";
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", &format!("printf '\\n{MARK}%s\\n' \"$PATH\"")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A shell rc that hangs shouldn't hang tower.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while child.try_wait().ok()?.is_none() {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    out.lines().rev().find_map(|l| l.strip_prefix(MARK)).map(str::to_owned)
}

/// Fails if the seat died while starting, with what its screen said.
fn check_started(address: &str) -> Result<()> {
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if let Some(why) = hc::died(address) {
            bail!("{address} exited as it started: {why}");
        }
    }
    Ok(())
}

fn up(name: Option<String>, cwd: Option<PathBuf>, space: Option<String>) -> Result<()> {
    let cwd = match cwd {
        Some(p) => p,
        None => std::env::current_dir()?,
    }
    .canonicalize()
    .context("project folder")?;
    let cwd_s = cwd.to_string_lossy().into_owned();
    let name = slug(&name.unwrap_or_else(|| cwd.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()));
    if name == store::PROJECTS_DIR {
        bail!("{name:?} is reserved; pick another --name");
    }
    let cfg = config::Config::load(&cwd)?;
    let project = Project::open(&store::project_path(&cwd)?)?;

    let store = Store::create(&Crew {
        name: name.clone(),
        cwd: cwd_s.clone(),
        lead: None,
        space: space.clone(),
        project: Some(project.id.clone()),
        seats: Default::default(),
        created_at: now(),
        updated_at: now(),
    })?;

    let role = LEAD_ROLE.replace("{crew}", &name).replace("{cwd}", &cwd_s);
    let argv = config::expand(&cfg.lead.argv, &[("role", &role), ("crew", &name), ("seat", "lead"), ("task", "")]);
    let mut labels = vec![("tower.crew".to_owned(), name.clone()), ("tower.seat".to_owned(), "lead".to_owned())];
    if let Some(space) = &space {
        // A tab id the app doesn't know yet becomes a new tab in that space.
        labels.push(("herdr.space".into(), space.clone()));
        labels.push(("herdr.tab".into(), format!("tower-{name}")));
    }
    let lead_name = format!("{name}-lead");
    let started = hc::run(hc::RunSpec {
        name: &lead_name,
        cwd: &cwd_s,
        labels,
        parent: false,
        keep: true,
        argv: with_env(&[("TOWER_CREW", &name), ("TOWER_SEAT", "lead")], argv),
    });
    let address = match started.and_then(|a| check_started(&a).map(|_| a)) {
        Ok(a) => a,
        Err(e) => {
            store.remove()?;
            return Err(e);
        }
    };
    store.update(|c| {
        c.lead = Some(address.clone());
        Ok(())
    })?;
    store.chat("system", &format!("Tower open for **{name}** in `{cwd_s}`. Lead is `{address}`."), None)?;
    println!("crew {name}: lead {address}");
    Ok(())
}

fn down(crew: &str) -> Result<()> {
    let store = Store::open(crew)?;
    let c = store.crew()?;
    for seat in c.seats.values() {
        let _ = hc::kill(&seat.address);
    }
    if let Some(lead) = &c.lead {
        let _ = hc::kill(lead);
    }
    let worktrees: Vec<_> = c.seats.values().filter_map(|s| s.worktree.clone()).collect();
    store.remove()?;
    println!("crew {crew} stood down");
    if !worktrees.is_empty() {
        println!("worktrees left in place:\n  {}", worktrees.join("\n  "));
    }
    Ok(())
}

fn ls(json: bool) -> Result<()> {
    let crews = store::crews()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&crews)?);
        return Ok(());
    }
    for c in crews {
        let lead = c.lead.as_deref().map(hc::state).unwrap_or_else(|| "-".into());
        println!("{:<20} {:<8} {} seats  {}", c.name, lead, c.seats.len(), c.cwd);
    }
    Ok(())
}

fn status(crew: &str, json: bool) -> Result<()> {
    let c = Store::open(crew)?.crew()?;
    let lead = c.lead.clone().unwrap_or_default();
    let rows: Vec<(String, String, String, String)> = std::iter::once(("lead".to_owned(), lead.clone(), hc::state(&lead), String::new()))
        .chain(c.seats.iter().map(|(seat, s)| (seat.clone(), s.address.clone(), hc::state(&s.address), s.task.clone())))
        .collect();
    if json {
        let v: Vec<_> = rows
            .iter()
            .map(|(seat, address, state, task)| serde_json::json!({"seat": seat, "address": address, "state": state, "task": task}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({"crew": c.name, "cwd": c.cwd, "seats": v}))?);
        return Ok(());
    }
    println!("crew {} in {}", c.name, c.cwd);
    for (seat, address, state, task) in rows {
        let task: String = task.lines().next().unwrap_or("").chars().take(60).collect();
        println!("  {seat:<12} {address:<6} {state:<8} {task}");
    }
    Ok(())
}

fn lead_of(store: &Store) -> Result<String> {
    store.crew()?.lead.context("this crew has no lead")
}

fn say(crew: &str, text: &str) -> Result<()> {
    let store = Store::open(crew)?;
    store.chat("human", text, None)?;
    if let Err(e) = hc::send(&lead_of(&store)?, &format!("[tower:human] {text}")) {
        store.chat("system", &format!("Couldn't reach the lead: {e:#}"), None)?;
        return Err(e);
    }
    Ok(())
}

fn answer(crew: &str, id: &str, text: &str) -> Result<()> {
    let store = Store::open(crew)?;
    let d = store.answer(id, text)?;
    store.chat("human", text, Some(id.to_owned()))?;
    let msg = format!("[tower:decision {id}] Q: {}\nA: {text}", d.question);
    if let Err(e) = hc::send(&lead_of(&store)?, &msg) {
        store.chat("system", &format!("Couldn't reach the lead: {e:#}"), None)?;
        return Err(e);
    }
    Ok(())
}

fn spawn(seat: &str, task: Option<String>, strip: Option<String>, worktree: bool) -> Result<()> {
    let crew = crew_name(None)?;
    let store = Store::open(&crew)?;
    let c = store.crew()?;
    let seat = slug(seat);
    if c.seats.get(&seat).is_some_and(|s| hc::state(&s.address) != "gone") {
        bail!("seat {seat} is taken by a live worker; message it with `hc send` or pick another seat");
    }
    let lead = c.lead.clone().context("this crew has no lead")?;
    // Resolve the strip before starting anything, so a typo costs nothing.
    let strip = match strip {
        Some(id) => {
            let project = crew_project(&store)?;
            let s = project.strip(&store::strip_id(&id)?)?;
            Some((project, s))
        }
        None => None,
    };
    let task = match (&strip, task) {
        (Some((_, s)), extra) => render_strip_task(s, extra.as_deref()),
        (None, Some(t)) => t,
        (None, None) => bail!("give the worker a task, a --strip, or both"),
    };
    if std::env::var("HC_TERMINAL_ID").ok().as_deref() != Some(lead.as_str()) {
        eprintln!("tower: note: not run from the lead's terminal, so this worker reports to {lead} but isn't its child");
    }

    let (cwd, wt) = if worktree { make_worktree(Path::new(&c.cwd), &crew, &seat)? } else { (c.cwd.clone(), None) };
    let cfg = config::Config::load(Path::new(&c.cwd))?;
    let role = WORKER_ROLE.replace("{crew}", &crew).replace("{seat}", &seat).replace("{lead}", &lead);
    let argv = config::expand(&cfg.worker(&seat).argv, &[("role", &role), ("task", &task), ("crew", &crew), ("seat", &seat), ("lead", &lead)]);
    let mut name = format!("{crew}-{seat}");
    name.truncate(32);
    let address = hc::run(hc::RunSpec {
        name: &name,
        cwd: &cwd,
        labels: vec![("tower.crew".into(), crew.clone()), ("tower.seat".into(), seat.clone())],
        parent: true,
        keep: false,
        argv: with_env(&[("TOWER_CREW", &crew), ("TOWER_SEAT", &seat), ("TOWER_LEAD", &lead)], argv),
    })?;
    check_started(&address)?;
    if let Some((project, s)) = &strip {
        project.update_strip(&s.id, |s| {
            s.seat = Some(seat.clone());
            s.crew = Some(crew.clone());
            s.log(&actor(None), Some(Bay::Active), &format!("{seat} started on it"));
            Ok(())
        })?;
    }
    store.update(|c| {
        c.seats.insert(seat.clone(), SeatInfo { address: address.clone(), cwd: cwd.clone(), task: task.clone(), worktree: wt.clone(), started_at: now() });
        Ok(())
    })?;
    let on = strip.map(|(_, s)| format!(" on {}", s.id)).unwrap_or_default();
    println!("{seat} is {address}{on}{}", wt.map(|w| format!(" in worktree {w}")).unwrap_or_default());
    Ok(())
}

/// A worker's first task, made from its strip.
fn render_strip_task(s: &Strip, extra: Option<&str>) -> String {
    let mut out = format!("Strip {}: {}\n\n", s.id, s.title);
    if !s.brief.trim().is_empty() {
        out += &format!("{}\n\n", s.brief.trim());
    }
    if let Some(d) = s.done_when.as_deref().filter(|d| !d.trim().is_empty()) {
        out += &format!("Done when: {}\n\n", d.trim());
    }
    if let Some(x) = extra.filter(|x| !x.trim().is_empty()) {
        out += &format!("{}\n\n", x.trim());
    }
    out += &format!(
        "Move it with `tower strip move {id} hold --why \"…\"` when blocked and `tower strip move {id} handoff --why \"…\"` when done; \
         log progress with `tower strip note {id} \"…\"`.",
        id = s.id
    );
    out
}

/// Who's acting: --by (the desk passes `human`), else $TOWER_SEAT, else the lead.
fn actor(by: Option<String>) -> String {
    by.or_else(|| std::env::var("TOWER_SEAT").ok().filter(|s| !s.is_empty())).unwrap_or_else(|| "lead".into())
}

/// The crew's project, filled in (and saved) for crews from before strips.
fn crew_project(store: &Store) -> Result<Project> {
    let c = store.crew()?;
    if let Some(pid) = &c.project {
        let dir = store::root()?.join(store::PROJECTS_DIR).join(pid);
        if dir.join("project.json").exists() {
            return Ok(Project { id: pid.clone(), dir });
        }
    }
    let project = Project::open(&store::project_path(Path::new(&c.cwd))?)?;
    if c.project.as_deref() != Some(project.id.as_str()) {
        store.update(|c| {
            c.project = Some(project.id.clone());
            Ok(())
        })?;
    }
    Ok(project)
}

/// --crew or $TOWER_CREW names the crew (and so the project). Without either,
/// the project comes from the cwd, with the busiest crew on it if there is one.
fn strip_scope(flag: Option<String>) -> Result<(Option<Store>, Project)> {
    if let Some(name) = flag.or_else(|| std::env::var("TOWER_CREW").ok().filter(|s| !s.is_empty())) {
        let store = Store::open(&name)?;
        let project = crew_project(&store)?;
        return Ok((Some(store), project));
    }
    let project = Project::open(&store::project_path(&std::env::current_dir()?)?)?;
    let crew = store::crews()?.into_iter().find(|c| {
        c.project.clone().or_else(|| store::project_path(Path::new(&c.cwd)).ok().map(|p| store::project_id(&p))).as_deref() == Some(project.id.as_str())
    });
    let store = match crew {
        Some(c) => {
            let store = Store::open(&c.name)?;
            crew_project(&store)?;
            Some(store)
        }
        None => None,
    };
    Ok((store, project))
}

/// Tells the lead about a strip change; a strip write never fails over it.
fn notify_lead(store: Option<&Store>, msg: &str) {
    let Some(store) = store else { return };
    let sent = lead_of(store).and_then(|lead| hc::send(&lead, msg));
    if let Err(e) = sent {
        eprintln!("tower: couldn't tell the lead: {e:#}");
    }
}

/// Workers may not file strips. Only an actor that comes from $TOWER_SEAT
/// counts: an explicit --by (the desk's `human`) wins even when the caller
/// inherited a worker's environment.
fn worker_filing(by: Option<&str>, seat_env: Option<&str>) -> bool {
    by.is_none() && seat_env.is_some_and(|s| !s.is_empty() && s != "lead")
}

fn is_worker(by: &str) -> bool {
    by != "human" && by != "lead"
}

fn strip_cmd(cmd: StripCmd, crew: Option<String>) -> Result<()> {
    let (store, project) = strip_scope(crew)?;
    // Every change bumps the crew so the desk refreshes.
    let touch = |store: &Option<Store>| -> Result<()> {
        if let Some(s) = store {
            s.update(|_| Ok(()))?;
        }
        Ok(())
    };
    match cmd {
        StripCmd::New { title, brief, done_when, by } => {
            if worker_filing(by.as_deref(), std::env::var("TOWER_SEAT").ok().as_deref()) {
                bail!("workers don't file strips; ask the lead (`hc send` it what you found)");
            }
            let by = actor(by);
            let brief = match brief {
                Some(b) => arg_text(b)?,
                None => String::new(),
            };
            let s = project.new_strip(&title, &brief, done_when.filter(|d| !d.trim().is_empty()), &by)?;
            touch(&store)?;
            if by == "human" {
                notify_lead(store.as_ref(), &format!("[tower:strip {}] human filed: {}", s.id, s.title));
            }
            println!("{}", s.id);
        }
        StripCmd::Ls { bays, all, json } => {
            let strips: Vec<Strip> = project
                .strips()?
                .into_iter()
                .filter(|s| if bays.is_empty() { all || s.bay != Bay::Cleared } else { bays.contains(&s.bay) })
                .collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&strips)?);
            } else if strips.is_empty() {
                println!("no strips");
            } else {
                for s in strips {
                    let seat = s.seat.as_deref().unwrap_or("-");
                    println!("{:<5} {:<8} {:<12} {}", s.id, s.bay, seat, s.title);
                }
            }
        }
        StripCmd::Show { id, json } => {
            let s = project.strip(&store::strip_id(&id)?)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&s)?);
            } else {
                print_strip(&s);
            }
        }
        StripCmd::Move { id, bay, why, by } => {
            let by = actor(by);
            let why = why.filter(|w| !w.trim().is_empty());
            let s = project.update_strip(&store::strip_id(&id)?, |s| {
                s.log(&by, Some(bay), why.as_deref().unwrap_or(&format!("moved to {bay}")));
                Ok(())
            })?;
            touch(&store)?;
            if by == "human" || (is_worker(&by) && matches!(bay, Bay::Hold | Bay::Handoff)) {
                let why = why.map(|w| format!(": {w}")).unwrap_or_default();
                notify_lead(store.as_ref(), &format!("[tower:strip {}] {by} moved to {bay}{why}", s.id));
            }
            println!("{} → {bay}", s.id);
        }
        StripCmd::Note { id, text, by } => {
            let by = actor(by);
            let text = arg_text(text)?;
            let s = project.update_strip(&store::strip_id(&id)?, |s| {
                s.log(&by, None, &text);
                Ok(())
            })?;
            touch(&store)?;
            if by == "human" {
                notify_lead(store.as_ref(), &format!("[tower:strip {}] human noted: {text}", s.id));
            }
        }
        StripCmd::Assign { id, seat, by } => {
            let by = actor(by);
            let (seat, crew) = if seat == "-" {
                (None, None)
            } else {
                let crew = store.as_ref().context("no crew to assign within; pass --crew")?.crew()?.name;
                (Some(slug(&seat)), Some(crew))
            };
            let s = project.update_strip(&store::strip_id(&id)?, |s| {
                s.seat = seat.clone();
                s.crew = crew.clone();
                let text = seat.as_deref().map_or("unassigned".to_owned(), |x| format!("assigned to {x}"));
                s.log(&by, None, &text);
                Ok(())
            })?;
            touch(&store)?;
            println!("{} {}", s.id, s.seat.map_or("unassigned".to_owned(), |x| format!("assigned to {x}")));
        }
    }
    Ok(())
}

fn projects(json: bool) -> Result<()> {
    let mut rows = dash::projects_in(&store::root()?)?;
    for c in rows.iter_mut().flat_map(|r| r.crews.iter_mut()) {
        c.lead_state = c.lead.as_deref().map(hc::state);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    for r in rows {
        let counts: Vec<String> = Bay::ALL.iter().filter(|b| r.strips[b.as_str()] > 0).map(|b| format!("{} {b}", r.strips[b.as_str()])).collect();
        let crews: Vec<String> = r.crews.iter().map(|c| format!("{} ({})", c.name, c.lead_state.as_deref().unwrap_or("-"))).collect();
        println!("{:<30} {:<8} {}", r.id, ago(r.updated_at), r.path);
        println!("    strips: {}   crews: {}", if counts.is_empty() { "none".into() } else { counts.join(" ") }, if crews.is_empty() { "none".into() } else { crews.join(", ") });
    }
    Ok(())
}

fn activity(project: Option<String>, limit: usize, json: bool) -> Result<()> {
    let root = store::root()?;
    let pid = match project {
        Some(p) => p,
        // Resolve without opening: a read never creates project state.
        None => store::project_id(&store::project_path(&std::env::current_dir()?)?),
    };
    if !dash::project_known(&root, &pid)? {
        bail!("no project {pid:?} (see `tower projects`)");
    }
    let events = dash::activity_in(&root, &pid, limit)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&events)?);
        return Ok(());
    }
    for e in events {
        let who = [e.crew.as_deref(), e.by.as_deref()].into_iter().flatten().collect::<Vec<_>>().join("/");
        let what = match e.kind {
            "strip" => format!("{} {}{}: {}", e.strip.unwrap_or_default(), e.title.unwrap_or_default(), e.bay.map(|b| format!(" → {b}")).unwrap_or_default(), e.text.unwrap_or_default()),
            "decision" => match e.answer {
                Some(a) => format!("{} answered: {a}", e.id.unwrap_or_default()),
                None => format!("{} asked: {}", e.id.unwrap_or_default(), e.question.unwrap_or_default()),
            },
            "seat" => format!("{} started: {}", e.seat.unwrap_or_default(), e.task.unwrap_or_default()),
            _ => e.text.unwrap_or_default(),
        };
        println!("{:<8} {:<8} {:<16} {what}", ago(e.ts), e.kind, who);
    }
    Ok(())
}

fn print_strip(s: &Strip) {
    println!("{} [{}] {}", s.id, s.bay, s.title);
    let seat = match (&s.seat, &s.crew) {
        (Some(seat), Some(crew)) => format!("{seat} ({crew})"),
        (Some(seat), None) => seat.clone(),
        _ => "unassigned".into(),
    };
    println!("seat: {seat}   filed by {} {}", s.created_by, ago(s.created_at));
    if !s.brief.trim().is_empty() {
        println!("\n{}", s.brief.trim());
    }
    if let Some(d) = &s.done_when {
        println!("\ndone when: {}", d.trim());
    }
    println!("\nlog:");
    for e in &s.log {
        let bay = e.bay.map(|b| format!(" → {b}")).unwrap_or_default();
        println!("  {:<8} {}{bay}: {}", ago(e.ts), e.by, e.text);
    }
}

fn ago(ts: u64) -> String {
    let secs = now().saturating_sub(ts) / 1000;
    match secs {
        0..60 => format!("{secs}s ago"),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

/// `~/.herdr/worktrees/<repo>/tower-<crew>-<seat>` on branch `tower/<crew>/<seat>`,
/// next to the checkouts the app's own New worktree makes.
fn make_worktree(repo: &Path, crew: &str, seat: &str) -> Result<(String, Option<String>)> {
    let home = std::env::var("HOME")?;
    let repo_name = repo.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into());
    let dir = PathBuf::from(home).join(".herdr/worktrees").join(repo_name).join(format!("tower-{crew}-{seat}"));
    let branch = format!("tower/{crew}/{seat}");
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["worktree", "add", "-b", &branch])
        .arg(&dir)
        .output()
        .context("running git worktree add")?;
    if !out.status.success() {
        bail!("git worktree add failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let d = dir.to_string_lossy().into_owned();
    Ok((d.clone(), Some(d)))
}

#[cfg(test)]
mod tests {
    use super::worker_filing;

    #[test]
    fn only_a_seat_actor_is_refused_filing() {
        assert!(worker_filing(None, Some("impl")));
        assert!(!worker_filing(None, Some("lead")));
        assert!(!worker_filing(None, Some("")));
        assert!(!worker_filing(None, None));
        assert!(!worker_filing(Some("human"), Some("impl")));
        assert!(!worker_filing(Some("lead"), Some("impl")));
    }
}
