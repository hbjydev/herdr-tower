# herdr-tower

A lead agent and its crew of workers on [herdr-core](https://herdr.dev/core/),
with a **desk** in the Herdr app where you talk to the lead. You see what the
lead says to you, the decisions it needs from you, and the work tracked as
strips on a board. The workers' chatter stays between the agents.

```
 you ⇄ tower desk / Tower home (Herdr mods)
         │ tower say / answer      ▲ tower reply / ask
         │ tower strip … --by human
       lead agent (hidden, or its own tab)
         │ tower spawn --strip S3  ▲ hc send <lead>, [tower:strip S3] …
       workers (shared tree, or --worktree)
         └─ tower strip note / move S3 hold|handoff
```

## The metaphor

Tower borrows from air traffic control:

- **Desk**: the controller's position. You talk to the lead here, and only here.
- **Clearances**: decision cards. The lead asks (`tower ask`) and keeps working;
  you answer on the desk when you're ready.
- **Strips and bays**: flight progress strips are tower's tickets. Each strip
  sits in a bay: `pending → active → hold → handoff → cleared`.
- **TRAFFIC**: an optional sidebar block listing each crew's lead and seats,
  with open clearances and the strips under each seat.
- **STCA** (short-term conflict alert): a seat that is blocked, for example
  stuck at a permission prompt, flashes STCA so you notice.
- **Tower home**: a full-window layout with projects, the strip board, the
  activity feed and the lead's chat side by side.

## Screenshots

![Tower home](docs/screenshots/home.png)
*Tower home: projects on the left, the strip board and activity feed, the lead's chat on the right.*

![Tower desk](docs/screenshots/desk.png)
*The desk: clearances and seats on the left, the conversation with the lead on the right.*

![A strip](docs/screenshots/strip.png)
*One strip up close: its brief, done-when, bay and log.*

## Install

You need [herdr-core](https://herdr.dev/core/) (`hc` on your `PATH`) and the
Herdr app.

```sh
cargo install --git https://github.com/hbjydev/herdr-tower --root ~/.local   # ~/.local/bin/tower, next to hc
# or, from a checkout:
cargo install --path . --root ~/.local

tower install-desk
```

`tower install-desk` writes into the Herdr app folder (`$HERDR_APP_HOME`, else
`~/.config/herdr-app`) and runs `herdr-app check` on each mod:

- `mods/tower-desk`: the desk.
- `mods/tower-home`: the Tower home dashboard.
- `mods/tower-strip`: the strip detail and new-strip dialog.
- `layouts/tower.json`: the Tower home layout. It is written when missing, and
  updated only while it still matches what tower last wrote. **An edited
  layout is never overwritten**; delete it to get the new one.
- `mods/atc-side/tower.js`: the TRAFFIC block, only if an `atc-side` sidebar
  mod is installed. tower lists anything that sidebar still needs to use it.

The mods are embedded in the binary and copied, not symlinked: Herdr refuses
mod folders and imports that point outside its own folder. Rerun both
commands after updating.

## Use

### The desk

Open it from the palette with **Tower desk**, or bind a key in `keys.json`:

```json
"global": { "ctrl-alt-t": { "command": "mod.open", "args": { "name": "tower-desk" } } }
```

- **+ open here** starts a crew for the focused terminal's project, with its
  lead in a new tab of that space. From a shell: `tower up [--name N] [--cwd D] [--space ID]`.
- **CHAT**: type to the lead. Clearances appear on the left; pick an option,
  or press *other* and type your answer.
- **BOARD**: the project's strips in their bays. Drag a strip between bays
  (dropping on HOLD asks why), click one to open it, or press **+ new strip**.
- Seats show WRK / BLK / DNE / IDL. Click one to peek at its terminal.

### Tower home

Open it from the palette with **Tower home** (it switches to the `tower`
layout). It lists every project that has crews or strips. For a project with
no crew, **open crew here** starts one.

### Strips

Strips belong to the project, not the crew, so they outlive `tower down`.
Worktrees of a repo share its project.

- **You** file, move and note strips on the board. The lead hears about each
  change as `[tower:strip S3] …`.
- **The lead** files strips (`tower strip new`), starts a worker on one
  (`tower spawn impl --strip S3`, which assigns it and moves it to `active`),
  reviews handoffs and clears them.
- **Workers** note progress, and move their strip to `hold` when blocked or
  `handoff` when done, always with `--why`. Both moves alert the lead.
  Workers can't file strips.

The full spec, including the JSON format, is in [docs/strips.md](docs/strips.md).

### Commands

**Crew**

| command | does |
|---|---|
| `tower up [--name N] [--cwd D] [--space ID]` | start a crew and its lead |
| `tower down <crew>` | stop a crew's agents and forget it (strips stay) |
| `tower ls [--json]` | list crews |
| `tower status [--crew C] [--json]` | the lead and seats, with their states |
| `tower root` | print the state folder |
| `tower install-desk` | install the mods and layout (see above) |

**Desk** (what the mods call for you)

| command | does |
|---|---|
| `tower say [--crew C] TEXT` | send your message to the lead (`-` reads stdin) |
| `tower answer [--crew C] ID ANSWER` | answer a clearance |

**Lead**

| command | does |
|---|---|
| `tower reply TEXT` | say something on the desk (`-` reads stdin) |
| `tower ask QUESTION [--option A]... [--why TEXT]` | put a clearance on the desk; returns at once |
| `tower spawn SEAT [TASK] [--strip S3] [--worktree]` | start a worker with a task, a strip, or both |

**Strips** (all take `--crew C`)

| command | does |
|---|---|
| `tower strip new TITLE [--brief TEXT\|-] [--done-when TEXT] [--by human]` | file a strip in `pending`; prints its id |
| `tower strip ls [--bay B]... [--all] [--json]` | list strips (hides `cleared` unless asked) |
| `tower strip show S3 [--json]` | one strip and its log |
| `tower strip move S3 BAY [--why TEXT] [--by human]` | move a strip to another bay |
| `tower strip note S3 TEXT [--by human]` | add a line to its log |
| `tower strip assign S3 SEAT\|-` | assign a seat, or `-` to unassign |

**Dashboard reads** (used by Tower home; formats in [docs/strips.md](docs/strips.md#dashboard-reads))

| command | does |
|---|---|
| `tower projects [--json]` | projects with their crews, strip counts and last update |
| `tower activity [--project P] [--limit N] [--json]` | one project's activity, newest first |

## Configure agents

`~/.config/tower/config.toml`, overridden per repo by `.tower.toml`:

```toml
[lead]
argv = ["claude", "--append-system-prompt", "{role}"]

[workers.default]
argv = ["claude", "--append-system-prompt", "{role}", "{task}"]

[workers.reviewer]   # seats named reviewer, reviewer-2, ...
argv = ["codex", "{task}"]
```

Placeholders: `{role}` (the role prompt from `prompts/`), `{task}`, `{crew}`,
`{seat}`, `{lead}`. The values above are the defaults for `[lead]` and
`[workers.default]`.

## State

Everything lives under `$XDG_STATE_HOME/tower/` (`tower root`):

```
tower/
  <crew>/
    crew.json            lead, seats, and the crew's project
    chat.jsonl           the desk transcript (you ⇄ lead)
    decisions/d<n>.json  one file per clearance
  projects/<pid>/
    project.json         { id, path, created_at }
    strips/S<n>.json     one file per strip
```

`<pid>` is the repo folder's name plus a short hash of its path. Only the CLI
writes these files; the mods read and watch them.

## Development

```sh
cargo test
cargo clippy --all-targets
```

- `mod/shared/` holds the modules the desk, home and strip mods all use
  (`ui.js`, `board.js`, `chat.js`, `card.js`). Herdr won't let a mod import
  outside its own folder, so each mod carries a copy. Edit `mod/shared/`,
  then run `mod/sync-shared.sh` to refresh the copies.
- Check a mod with `herdr-app check mod/tower-desk` (likewise `tower-home`
  and `tower-strip`).
- The mods, layout and role prompts (`prompts/`) are compiled into the
  binary, so reinstall and rerun `tower install-desk` to try changes in the app.

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
