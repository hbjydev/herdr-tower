// Tower home: the dashboard behind layouts/tower.json.
//
//   rail (projects) | strip board          | chat with the crew lead
//                   | activity (newest up) |
//
// Projects come from `tower projects --json`, the feed from `tower activity --json`
// (docs/strips.md, "Dashboard reads"); strips, chat and decisions are read straight
// from `tower root`, which is watched. Writes all go through the tower CLI.
//
// board.js, card.js, chat.js and ui.js are copies of mod/shared/ (desk and tower-strip use them too).
// With props { part: "bar" } this mod draws only the layout's draggable title bar.

import { View, div } from "gpui-kit";
import { v_flex, h_flex, h_resizable, v_resizable, resizable_panel } from "gpui-base";
import { run, focused, watchFolder, checking, nextCommand, props } from "herdr";
import { C, hhmm, readJson, towerExec, label, button } from "./ui.js";
import { StripBoard, edgeOf, BAYS } from "./board.js";
import { CrewChat } from "./chat.js";

const LEAD = { working: C.green, idle: C.grey, blocked: C.red, done: C.lime, gone: C.dimGrey };
const leadTint = (s) => LEAD[s] ?? C.grey;
const KIND = { strip: ["STR", C.lime], decision: ["CLR", C.orange], seat: ["SEAT", C.map], system: ["SYS", C.dimGrey] };
const base = (p) => (p ?? "").split("/").filter(Boolean).pop() ?? "";
const firstLine = (t) => String(t ?? "").split("\n")[0];

export default class TowerHome extends View {
  init(_props, cx) {
    this.part = props()?.part ?? "home";
    if (this.part === "bar") return;
    this.root = null;
    this.projects = [];
    this.selId = props()?.project ?? null;
    this.crews = []; // crew.json of the selected project's crews
    this.crewSel = null;
    this.activity = [];
    this.error = null;
    this.busy = false;
    this.handle = cx.focus_handle();
    this.board = new StripBoard({ handle: this.handle, owner: this });
    this.chat = new CrewChat();
    if (checking()) return;

    cx.spawn(async (cx) => {
      const r = await towerExec(["root"]);
      if (r.code !== 0) { this.error = `tower CLI unavailable: ${(r.stderr || "").trim() || "not on PATH"}`; cx.notify(); return; }
      this.root = r.stdout.trim();
      await this.load();
      cx.notify();
      for (;;) {
        try { await watchFolder(this.root); } // recursive: crews and projects/ alike
        catch { await new Promise((res) => cx.timer.after(3000, () => res())); }
        await this.load();
        cx.notify();
      }
    });
    cx.spawn(async (cx) => {
      for (;;) {
        const c = await nextCommand();
        if (c === "focus") this.handle.focus();
        cx.notify();
      }
    });
  }

  async load() {
    const r = await towerExec(["projects", "--json"]);
    if (r.code !== 0) { this.error = (r.stderr || "tower projects failed").trim(); return; }
    try { this.projects = JSON.parse(r.stdout); } catch { this.error = "tower projects: bad JSON"; return; }
    this.error = null;
    if (!this.projects.some((p) => p.id === this.selId)) this.selId = this.pickProject();
    await this.loadProject();
  }

  // The project holding the focused terminal's folder, else the most recent one.
  pickProject() {
    const cwd = focused()?.cwd;
    const here = cwd && this.projects.find((p) => p.path && (cwd === p.path || cwd.startsWith(p.path + "/")));
    return (here ?? this.projects[0])?.id ?? null;
  }

  project() { return this.projects.find((p) => p.id === this.selId) ?? null; }
  crew() { return this.crews.find((c) => c.name === this.crewSel) ?? null; }

  async loadProject() {
    const p = this.project();
    const crews = [];
    for (const c of p?.crews ?? []) {
      const j = await readJson(`${this.root}/${c.name}/crew.json`);
      if (j?.name) crews.push({ ...j, lead_state: c.lead_state });
    }
    // Busiest first: a working lead, then the most recently touched crew.
    crews.sort((a, b) => (b.lead_state === "working") - (a.lead_state === "working") || (b.updated_at ?? 0) - (a.updated_at ?? 0));
    this.crews = crews;
    if (!crews.some((c) => c.name === this.crewSel)) this.crewSel = crews[0]?.name ?? null;
    this.board.setScope({ project: p?.id ?? null, path: p?.path ?? null, crew: this.crewSel });
    await this.board.load(this.root);
    await this.chat.load(this.root, this.crew());
    if (!p) { this.activity = []; return; }
    const a = await towerExec(["activity", "--project", p.id, "--limit", "200", "--json"]);
    try { this.activity = a.code === 0 ? JSON.parse(a.stdout) : []; } catch { this.activity = []; }
  }

  select(cx, id) {
    if (id === this.selId) return;
    this.selId = id; this.crewSel = null;
    cx.spawn(async (cx) => { await this.loadProject(); cx.notify(); });
    cx.notify();
  }

  openCrew(cx) {
    const p = this.project();
    if (!p?.path || this.busy) return;
    cx.spawn(async (cx) => {
      this.busy = true; this.error = null; cx.notify();
      const r = await towerExec(["up", "--cwd", p.path]);
      this.busy = false;
      if (r.code !== 0) this.error = (r.stderr || r.stdout || "tower up failed").trim();
      await this.load();
      cx.notify();
    });
  }

  // ---- panes

  rail() {
    return v_flex().id("twr-rail").size_full().bg(C.panel).overflow_y_scrollbar()
      .child(h_flex().h(32).px(10).items_center().flex_none().border_b_1().border_color(C.edge)
        .child(label(`projects ${this.projects.length || ""}`)))
      .when(!this.projects.length, (el) => el.child(div().p(10).text_size(11.5).text_color(C.dimGrey).child("NO TRAFFIC")))
      .children(this.projects.map((p) => {
        const sel = p.id === this.selId;
        const n = p.strips ?? {};
        return h_flex().id(`p-${p.id}`).flex_none().items_stretch().cursor_pointer()
          .when(sel, (el) => el.bg(C.edge)).hover((el) => el.bg(C.edge))
          .tooltip(`${p.path ?? p.id}`)
          .on_click((_e, cx) => this.select(cx, p.id))
          .child(div().w(3).flex_none().when(sel, (el) => el.bg(C.lime)))
          .child(v_flex().flex_1().min_w(0).px(8).py(6).gap(3)
            .child(h_flex().gap(6).items_center()
              .child(div().flex_1().min_w(0).truncate().text_size(12.5).font_semibold().text_color(sel ? C.white : C.grey)
                .child((base(p.path) || p.id).toUpperCase()))
              // One dot per crew, its lead's state.
              .children((p.crews ?? []).map((c) => div().w(7).h(7).flex_none().bg(leadTint(c.lead_state)))))
            // In-flight strips by bay, as coloured counts.
            .child(h_flex().gap(8)
              .children(BAYS.filter((b) => b !== "cleared" && n[b]).map((b) => h_flex().gap(3).items_center()
                .child(div().w(3).h(10).bg(edgeOf(b)))
                .child(div().text_size(10.5).text_color(edgeOf(b) === C.dimGrey ? C.grey : edgeOf(b)).child(String(n[b])))))
              .when(!BAYS.some((b) => b !== "cleared" && n[b]), (el) => el.child(div().text_size(10.5).text_color(C.dimGrey)
                .child(n.cleared ? `${n.cleared} cleared` : "no strips")))));
      }));
  }

  chatPane() {
    const p = this.project();
    const crew = this.crew();
    const bar = h_flex().h(32).px(10).gap(6).items_center().flex_none().border_b_1().border_color(C.edge).bg(C.panel)
      .child(label("lead", C.grey))
      .children(this.crews.map((c) => div().id(`crew-${c.name}`).px(6).py(1).flex_none().text_size(11).cursor_pointer()
        .text_color(c.name === this.crewSel ? C.bg : leadTint(c.lead_state)).when(c.name === this.crewSel, (el) => el.bg(C.map))
        .on_click((_e, cx) => {
          this.crewSel = c.name; this.chat.answering = null;
          cx.spawn(async (cx) => { await this.loadProject(); cx.notify(); });
        })
        .child(c.name.toUpperCase())))
      .child(div().flex_1())
      .when(Boolean(crew), (el) => el.child(label(crew.lead_state ?? "-", leadTint(crew.lead_state))));
    if (!crew) {
      return v_flex().size_full().bg(C.bg).child(bar)
        .child(v_flex().flex_1().items_center().justify_center().gap(10).p(16)
          .child(div().text_size(14).font_bold().text_color(C.dimGrey).child("NO CREW"))
          .when(Boolean(p?.path), (el) => el.child(div().text_size(11).text_color(C.grey).child(p.path)))
          .when(Boolean(this.error), (el) => el.child(div().text_size(11.5).text_color(C.red).child(this.error)))
          .when(Boolean(p?.path), (el) => el.child(button("crew-up", this.busy ? "…" : "open crew here", C.lime, (_e, cx) => this.openCrew(cx)))));
    }
    return v_flex().size_full().bg(C.bg).child(bar)
      // Clearances + seats: a fixed-size box that clips and scrolls on its own, so a long
      // seat list never paints into the transcript under it.
      .child(div().id("twr-chat-top-box").flex_none().max_h(320).overflow_hidden().border_b_1().border_color(C.edge)
        .child(v_flex().id("twr-chat-top").max_h(320).p(10).gap(12).overflow_y_scrollbar()
          .child(this.chat.clearances())
          .child(this.chat.seats())))
      .child(this.chat.conversation());
  }

  activityRow(e, i) {
    const [kode, color] = KIND[e.kind] ?? [String(e.kind ?? "?").toUpperCase(), C.grey];
    const tone = e.kind === "strip" && e.bay ? edgeOf(e.bay) : color;
    const row = h_flex().id(`act-${i}`).flex_none().gap(8).px(10).py(2).items_start().hover((el) => el.bg(C.panel))
      .child(div().w(34).flex_none().text_size(10.5).text_color(C.dimGrey).child(hhmm(e.ts)))
      .child(div().w(34).flex_none().text_size(10.5).font_bold().text_color(tone).child(kode));
    const text = (t, c = C.white) => div().flex_1().min_w(0).truncate().text_size(12).text_color(c).child(t);
    if (e.kind === "strip") {
      const strip = this.board.strips.find((s) => s.id === e.strip);
      return row
        .child(h_flex().id(`act-${i}-strip`).flex_none().items_stretch().cursor_pointer().border_1().border_color(C.edge)
          .hover((el) => el.bg(C.edge)).tooltip(`${e.strip} · ${e.title ?? ""} · open`)
          .on_click((_e, cx) => { this.board.open(e.strip); cx.notify(); }) // the tower-strip overlay
          .child(div().w(3).bg(edgeOf(strip?.bay ?? e.bay)))
          .child(div().px(4).text_size(10.5).font_bold().text_color(C.lime).child(e.strip)))
        .child(div().flex_none().text_size(11).text_color(e.by === "human" ? C.map : e.by === "lead" ? C.lime : C.grey).child(String(e.by ?? "?").toUpperCase()))
        .when(Boolean(e.bay), (el) => el.child(div().flex_none().text_size(11).text_color(edgeOf(e.bay)).child(`→ ${e.bay.toUpperCase()}`)))
        // The CLI's default move text just repeats the bay.
        .child(text(e.bay && e.text === `moved to ${e.bay}` ? "" : firstLine(e.text), C.grey));
    }
    if (e.kind === "decision") {
      return row.child(div().flex_none().text_size(11).text_color(C.orange).child(e.id ?? ""))
        .child(text(e.answer ? `${firstLine(e.question)} → ${firstLine(e.answer)}` : firstLine(e.question), e.answer ? C.grey : C.white));
    }
    if (e.kind === "seat") {
      return row.child(div().flex_none().text_size(11).text_color(C.lime).child(String(e.seat ?? "").toUpperCase()))
        .child(text(firstLine(e.task), C.grey));
    }
    return row.child(text(firstLine(e.text).replace(/\*\*/g, ""), C.grey));
  }

  activityPane() {
    return v_flex().size_full().bg(C.bg)
      .child(h_flex().h(28).px(10).items_center().flex_none().border_b_1().border_color(C.edge).bg(C.panel)
        .child(label(`activity ${this.activity.length || ""}`)))
      .child(v_flex().id("twr-activity").flex_1().min_h(0).py(4).overflow_y_scrollbar()
        .children(this.activity.length ? this.activity.map((e, i) => this.activityRow(e, i))
          : [div().px(10).text_size(11.5).text_color(C.dimGrey).child("NIL")]));
  }

  render() {
    if (this.part === "bar") {
      return h_flex().size_full().px(14).gap(10).items_center().bg(C.panel).border_b_1().border_color(C.edge)
        .child(div().text_size(13).font_bold().text_color(C.lime).child("TWR"))
        .child(label("home", C.grey))
        .child(div().flex_1())
        .child(button("next-layout", "next layout", C.dimGrey, () => run("layout.switch", {})));
    }
    const body = !this.projects.length
      ? v_flex().size_full().items_center().justify_center().gap(8)
        .child(div().text_size(16).font_bold().text_color(C.dimGrey).child("NO TRAFFIC"))
        .child(div().text_size(11.5).text_color(this.error ? C.red : C.grey)
          .child(this.error ?? "no tower projects yet: `tower up` in a repo, or file a strip there"))
      : h_resizable("twr-home-cols").size_full()
        .child(resizable_panel().size(230).size_range(150, 420).child(this.rail()))
        .child(resizable_panel().child(v_resizable("twr-home-center").size_full()
          .child(resizable_panel().child(this.board.view()))
          .child(resizable_panel().size(220).size_range(80, 700).child(this.activityPane()))))
        .child(resizable_panel().size(400).size_range(260, 900).child(this.chatPane()));
    return v_flex().id("tower-home").size_full().bg(C.bg).track_focus(this.handle)
      .on_key_down((e, cx) => {
        if (e.key !== "escape") return;
        if (!(this.board.escape() || this.chat.escape())) return;
        cx.notify(); cx.stop_propagation();
      })
      .child(body);
  }

  async close() { if (this.part !== "bar") { this.chat.release(); this.board.release(); } }
}
