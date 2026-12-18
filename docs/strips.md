# Strips

Strips are tower's tickets, after the flight progress strips an ATC controller
moves between bays. One strip is one unit of work. Strips belong to a
**project**, not a crew, so they outlive `tower down`.

## Storage

```
$XDG_STATE_HOME/tower/                  (`tower root`)
  <crew>/crew.json                      gains "project": "<pid>"
  projects/<pid>/                       home for any project-local state
    project.json                        { "id", "path", "created_at" }
    strips/S<n>.json                    one file per strip
```

- `<pid>` = `<slug(basename)>-<first 8 hex of sha256(canonical path)>`, where the
  path is the repo's main checkout: the parent of `git rev-parse --path-format=absolute --git-common-dir`
  (so worktrees resolve to the same project); outside git, the canonical cwd.
- `projects` is a reserved crew name (`tower up --name projects` is refused).
  Code that iterates `tower root` for crews must skip it (it has no crew.json, so
  existing loops already do).
- As with crews: only the CLI writes, the desk watches. Writes are atomic
  (tmp + rename); ids are allocated with `create_new` like decisions.

## Strip JSON

```json
{
  "id": "S3",
  "title": "Add strip board to the desk",
  "brief": "What to do, files, context. Markdown.",
  "done_when": "What 'done' means. Markdown, optional.",
  "bay": "pending",
  "seat": "impl",
  "crew": "tower-dev",
  "created_by": "lead",
  "created_at": 1766000000000,
  "updated_at": 1766000000000,
  "log": [
    { "ts": 1766000000000, "by": "lead", "bay": "pending", "text": "created" },
    { "ts": 1766000000500, "by": "impl", "bay": "hold", "text": "blocked on d3" }
  ]
}
```

`seat` and `crew` are null when unassigned. `done_when` may be null. `log[].bay`
is present only when that entry moved the strip. Timestamps are ms.

## Bays

`pending → active → hold → handoff → cleared`. Any bay may move to any other
(re-opening a cleared strip is allowed). Strips are never deleted.

| bay     | meaning                                 | edge colour (desk)   |
|---------|-----------------------------------------|----------------------|
| pending | filed, not started                      | dim                  |
| active  | a seat is working it                    | lime / WRK colour    |
| hold    | blocked; the log says why               | amber / BLK colour   |
| handoff | done by its seat, waiting on review     | cyan                 |
| cleared | accepted, finished                      | dim green / DNE      |

## CLI

Actor (`by`): `--by human` when the desk calls; otherwise `$TOWER_SEAT` if set
(workers); otherwise `lead`. `--crew` works as elsewhere; the project comes from
the crew's `project` (or, with no crew, from the cwd).

- `tower strip new "title" [--brief TEXT|-] [--done-when TEXT] [--by human]` → prints the id.
  Workers may not create strips (refused when `$TOWER_SEAT` is set).
- `tower strip ls [--bay B]... [--all] [--json]` — default hides `cleared`.
- `tower strip show S3 [--json]`
- `tower strip move S3 <bay> [--why TEXT] [--by human]`
- `tower strip note S3 "text" [--by human]`
- `tower strip assign S3 <seat|->` — sets seat (and crew), `-` unassigns.
- `tower spawn <seat> --strip S3` — task text becomes the rendered strip
  (id, title, brief, done_when, and "move it with `tower strip move S3 …`");
  assigns the seat and moves the strip to `active`. `task` stays accepted
  (either a task or `--strip`, or both: the task is appended as extra context).

Notifications to the lead (`hc send`, like `[tower:human]`): when the **human**
creates, moves or notes a strip, and when a **worker** moves one to `hold` or
`handoff`:
`[tower:strip S3] impl moved to hold: blocked on d3`.
Each strip change also bumps the crew's `updated_at` so the desk refreshes.

## Dashboard reads

Two read-only commands for a dashboard. Neither writes anything: crews from
before strips (no `project` in crew.json) are matched by resolving their `cwd`
to a project id on the fly, without back-filling, and a project that only
crews know about yet (no `projects/<pid>/` folder) still gets a row.

### `tower projects [--json]`

One row per project, most recently updated first:

```json
[
  {
    "id": "herdr-tower-0619558e",
    "path": "/home/me/src/herdr-tower",
    "crews": [
      { "name": "tower-dev", "lead": "t2c", "lead_state": "working" }
    ],
    "strips": { "active": 1, "cleared": 4, "handoff": 0, "hold": 1, "pending": 2 },
    "updated_at": 1766000000000
  }
]
```

- `path`: from `project.json`, or for a crew-only project, the crew's resolved
  main checkout.
- `crews`: crews whose project is this id. `lead` is null when the crew has no
  lead; `lead_state` is the lead's agent state from `hc` (`working`, `idle`,
  `gone`, …) and is absent when `lead` is null.
- `strips`: a count for every bay, zeros included.
- `updated_at`: the max of the strips' and crews' `updated_at` (for a project
  folder with neither, its `created_at`). ms.

### `tower activity [--project PID] [--limit N] [--json]`

One merged feed for a project, newest first, at most `N` events (default 200).
`--project` defaults to the cwd's project; an unknown id is an error. Every
event has `ts` (ms) and `kind`; the other fields appear only where they apply.

| kind       | fields                                                     | source |
|------------|------------------------------------------------------------|--------|
| `strip`    | `by`, `strip` (id), `title`, `bay`?, `text`                | each strip `log[]` entry; `bay` only when it moved the strip |
| `decision` | `crew`, `by`, `id`, `question`, `answer`?                  | two events per decision: asked (`by: "lead"`, at `asked_at`) and, once answered, answered (`by: "human"`, `answer`, at `answered_at`) |
| `seat`     | `crew`, `seat`, `task` (first line)                        | each seat in crew.json, at `started_at` |
| `system`   | `crew`, `text`                                             | `chat.jsonl` lines `from: "system"` |

Human and lead chat lines are not in the feed (chat has its own pane). Seats
are the crew's current seats, so a respawned seat shows only its latest start.

```json
[
  { "ts": 1766000000500, "kind": "strip", "by": "impl", "strip": "S3",
    "title": "Add strip board", "bay": "hold", "text": "blocked on d3" },
  { "ts": 1766000000400, "kind": "decision", "crew": "tower-dev", "by": "human",
    "id": "d3", "question": "Ship it?", "answer": "yes" },
  { "ts": 1766000000300, "kind": "seat", "crew": "tower-dev", "seat": "impl",
    "task": "Strip S3: Add strip board" },
  { "ts": 1766000000100, "kind": "system", "crew": "tower-dev",
    "text": "Tower open for **tower-dev** …" }
]
```
