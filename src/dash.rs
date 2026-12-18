//! Read-only views for the dashboard: `tower projects` and `tower activity`.
//! Nothing here writes; crews from before strips are matched to a project by
//! resolving their cwd, without back-filling crew.json.

use crate::store::{self, Bay, ChatLine, Crew, Decision, PROJECTS_DIR, Project, ProjectInfo, Strip};
use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The crew's project id: its `project` field, else resolved from its cwd.
pub fn crew_project_id(c: &Crew) -> Option<String> {
    c.project.clone().or_else(|| store::project_path(Path::new(&c.cwd)).ok().map(|p| store::project_id(&p)))
}

#[derive(Debug, Serialize)]
pub struct CrewRef {
    pub name: String,
    pub lead: Option<String>,
    /// The lead's agent state ("working", "idle", "gone", …); filled in by the CLI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lead_state: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProjectRow {
    pub id: String,
    pub path: String,
    pub crews: Vec<CrewRef>,
    /// Count per bay, every bay present.
    pub strips: BTreeMap<String, usize>,
    pub updated_at: u64,
}

fn project_dir(root: &Path, id: &str) -> std::path::PathBuf {
    root.join(PROJECTS_DIR).join(id)
}

fn strips_of(root: &Path, id: &str) -> Vec<Strip> {
    let dir = project_dir(root, id);
    if !dir.join("strips").is_dir() {
        return vec![];
    }
    Project { id: id.into(), dir }.strips().unwrap_or_default()
}

/// One row per project: every `projects/<id>/`, plus projects only crews know about yet.
pub fn projects_in(root: &Path) -> Result<Vec<ProjectRow>> {
    let mut rows: BTreeMap<String, ProjectRow> = BTreeMap::new();
    let new_row = |id: &str, path: String, updated_at: u64| ProjectRow {
        id: id.into(),
        path,
        crews: vec![],
        strips: Bay::ALL.iter().map(|b| (b.to_string(), 0)).collect(),
        updated_at,
    };
    if let Ok(entries) = fs::read_dir(root.join(PROJECTS_DIR)) {
        for e in entries.flatten() {
            let Ok(text) = fs::read_to_string(e.path().join("project.json")) else { continue };
            let Ok(info) = serde_json::from_str::<ProjectInfo>(&text) else { continue };
            let mut row = new_row(&info.id, info.path, info.created_at);
            for s in strips_of(root, &info.id) {
                *row.strips.entry(s.bay.to_string()).or_default() += 1;
                row.updated_at = row.updated_at.max(s.updated_at);
            }
            rows.insert(info.id, row);
        }
    }
    for c in store::crews_in(root)? {
        let Some(pid) = crew_project_id(&c) else { continue };
        let row = rows.entry(pid.clone()).or_insert_with(|| {
            let path = store::project_path(Path::new(&c.cwd)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| c.cwd.clone());
            new_row(&pid, path, 0)
        });
        row.updated_at = row.updated_at.max(c.updated_at);
        row.crews.push(CrewRef { name: c.name, lead: c.lead, lead_state: None });
    }
    let mut out: Vec<ProjectRow> = rows.into_values().collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.updated_at));
    Ok(out)
}

/// One activity feed entry. `kind` is strip, decision, seat or system; the
/// other fields are present only where they apply.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Event {
    pub ts: u64,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crew: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// kind strip: the strip's id and title; `bay` when the entry moved it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bay: Option<Bay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// kind decision: `answer` is set on the answered event only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// kind seat: the seat and the first line of its task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
}

/// Newest first; events with the same ts keep their reverse gathering order,
/// so a strip's log entries in one ms still read newest-first.
pub fn merge(mut events: Vec<Event>, limit: usize) -> Vec<Event> {
    events.reverse();
    events.sort_by_key(|e| std::cmp::Reverse(e.ts));
    events.truncate(limit);
    events
}

/// Whether `id` names a project: it has a folder, or a crew resolves to it.
pub fn project_known(root: &Path, id: &str) -> Result<bool> {
    Ok(project_dir(root, id).join("project.json").exists() || store::crews_in(root)?.iter().any(|c| crew_project_id(c).as_deref() == Some(id)))
}

pub fn activity_in(root: &Path, pid: &str, limit: usize) -> Result<Vec<Event>> {
    let mut ev = vec![];
    for s in strips_of(root, pid) {
        for e in &s.log {
            ev.push(Event {
                ts: e.ts,
                kind: "strip",
                by: Some(e.by.clone()),
                strip: Some(s.id.clone()),
                title: Some(s.title.clone()),
                bay: e.bay,
                text: Some(e.text.clone()),
                ..Default::default()
            });
        }
    }
    for c in store::crews_in(root)? {
        if crew_project_id(&c).as_deref() != Some(pid) {
            continue;
        }
        let dir = root.join(&c.name);
        let crew = Some(c.name.clone());
        for (seat, s) in &c.seats {
            let task = s.task.lines().next().unwrap_or("").to_owned();
            ev.push(Event { ts: s.started_at, kind: "seat", crew: crew.clone(), seat: Some(seat.clone()), task: Some(task), ..Default::default() });
        }
        if let Ok(entries) = fs::read_dir(dir.join("decisions")) {
            for e in entries.flatten() {
                let Ok(d) = fs::read_to_string(e.path()).map_err(anyhow::Error::from).and_then(|t| Ok(serde_json::from_str::<Decision>(&t)?)) else { continue };
                let asked = Event { kind: "decision", crew: crew.clone(), id: Some(d.id.clone()), question: Some(d.question.clone()), ..Default::default() };
                if let (Some(answer), Some(at)) = (&d.answer, d.answered_at) {
                    ev.push(Event { ts: at, by: Some("human".into()), answer: Some(answer.clone()), ..asked.clone() });
                }
                ev.push(Event { ts: d.asked_at, by: Some("lead".into()), ..asked });
            }
        }
        if let Ok(text) = fs::read_to_string(dir.join("chat.jsonl")) {
            for l in text.lines().filter_map(|l| serde_json::from_str::<ChatLine>(l).ok()).filter(|l| l.from == "system") {
                ev.push(Event { ts: l.ts, kind: "system", crew: crew.clone(), text: Some(l.text), ..Default::default() });
            }
        }
    }
    Ok(merge(ev, limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tower-dash-{}-{name}-{}", std::process::id(), store::now()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn crew(root: &Path, name: &str, cwd: &Path, project: Option<&str>, updated_at: u64) {
        fs::create_dir_all(root.join(name)).unwrap();
        let c = Crew {
            name: name.into(),
            cwd: cwd.to_string_lossy().into_owned(),
            lead: Some(format!("{name}-lead")),
            space: None,
            project: project.map(str::to_owned),
            seats: Default::default(),
            created_at: 1,
            updated_at,
        };
        fs::write(root.join(name).join("crew.json"), serde_json::to_string(&c).unwrap()).unwrap();
    }

    fn ev(ts: u64, text: &str) -> Event {
        Event { ts, kind: "system", text: Some(text.into()), ..Default::default() }
    }

    #[test]
    fn merge_is_newest_first_and_limited() {
        let out = merge(vec![ev(5, "a"), ev(9, "b"), ev(1, "c"), ev(9, "d"), ev(7, "e")], 4);
        let texts: Vec<_> = out.iter().map(|e| e.text.as_deref().unwrap()).collect();
        // Same-ts events: the one gathered later comes first.
        assert_eq!(texts, ["d", "b", "e", "a"]);
        assert!(merge(vec![], 10).is_empty());
    }

    #[test]
    fn projects_match_crews_by_field_or_cwd_without_writing() {
        let root = tmp("projects");
        let repo = root.join("work/repo");
        fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&repo).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&["worktree", "add", "-q", "-b", "side", root.join("work/side").to_str().unwrap()]);
        let repo_id = store::project_id(&repo);

        // A project with strips and a crew pointing at it by field.
        let p = Project::open_in(&root, Path::new("/elsewhere/alpha")).unwrap();
        p.new_strip("one", "", None, "lead").unwrap();
        let s2 = p.new_strip("two", "", None, "lead").unwrap();
        p.update_strip(&s2.id, |s| {
            s.log("impl", Some(Bay::Hold), "blocked");
            Ok(())
        })
        .unwrap();
        crew(&root, "a", Path::new("/elsewhere/alpha"), Some(&p.id), 10);
        // Two old-style crews (no project field) on the repo and its worktree.
        crew(&root, "b", &repo, None, 50);
        crew(&root, "c", &root.join("work/side"), None, 20);

        let rows = projects_in(&root).unwrap();
        assert_eq!(rows.len(), 2);
        let r = rows.iter().find(|r| r.id == repo_id).unwrap();
        assert_eq!(r.path, repo.to_string_lossy());
        assert_eq!(r.crews.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!(r.updated_at, 50);
        assert!(r.strips.values().all(|&n| n == 0) && r.strips.len() == 5);
        let a = rows.iter().find(|r| r.id == p.id).unwrap();
        assert_eq!(a.crews[0].name, "a");
        assert_eq!((a.strips["pending"], a.strips["hold"]), (1, 1));
        assert!(a.updated_at > 10);
        // Reading wrote nothing: no folder for the crew-only project, no back-fill.
        assert!(!root.join(PROJECTS_DIR).join(&repo_id).exists());
        assert!(!fs::read_to_string(root.join("b/crew.json")).unwrap().contains("\"project\""));
        assert!(project_known(&root, &repo_id).unwrap());
        assert!(!project_known(&root, "nope-00000000").unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn activity_merges_sources_for_one_project() {
        let root = tmp("activity");
        let p = Project::open_in(&root, Path::new("/x/proj")).unwrap();
        let s = p.new_strip("t", "", None, "lead").unwrap();
        crew(&root, "a", Path::new("/x/proj"), Some(&p.id), 1);
        crew(&root, "other", Path::new("/x/other"), Some("other-12345678"), 1);
        let store = store::Store::open_in(&root, "a").unwrap();
        let other = store::Store::open_in(&root, "other").unwrap();
        store.chat("system", "tower open", None).unwrap();
        store.chat("human", "hi", None).unwrap();
        store.chat("lead", "hello", None).unwrap();
        other.chat("system", "not ours", None).unwrap();
        let id = store.ask("ship?", None, vec![]).unwrap();
        store.answer(&id, "yes").unwrap();
        store
            .update(|c| {
                c.seats.insert("impl".into(), store::SeatInfo { address: "x".into(), cwd: "/x".into(), task: "Strip S1: t\n\nmore".into(), worktree: None, started_at: store::now() });
                Ok(())
            })
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        p.update_strip(&s.id, |s| {
            s.log("impl", Some(Bay::Handoff), "done");
            Ok(())
        })
        .unwrap();

        let ev = activity_in(&root, &p.id, 200).unwrap();
        let kinds: Vec<_> = ev.iter().map(|e| e.kind).collect();
        assert!(ev.windows(2).all(|w| w[0].ts >= w[1].ts), "not newest first");
        assert_eq!(kinds.iter().filter(|k| **k == "system").count(), 1);
        assert_eq!(kinds.iter().filter(|k| **k == "decision").count(), 2);
        assert_eq!(kinds.iter().filter(|k| **k == "strip").count(), 2);
        assert_eq!(kinds.iter().filter(|k| **k == "seat").count(), 1);
        assert_eq!(ev[0].kind, "strip");
        assert_eq!(ev[0].bay, Some(Bay::Handoff));
        let seat = ev.iter().find(|e| e.kind == "seat").unwrap();
        assert_eq!(seat.task.as_deref(), Some("Strip S1: t"));
        let answered = ev.iter().find(|e| e.answer.is_some()).unwrap();
        assert_eq!((answered.answer.as_deref(), answered.by.as_deref()), (Some("yes"), Some("human")));
        assert!(ev.iter().all(|e| e.text.as_deref() != Some("hi") && e.text.as_deref() != Some("not ours")));
        assert_eq!(activity_in(&root, &p.id, 2).unwrap().len(), 2);
        fs::remove_dir_all(root).unwrap();
    }
}
