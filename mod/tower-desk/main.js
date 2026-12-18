// Tower desk: where the person talks to a crew's lead agent.
//
// CHAT shows only what the lead says to the person (`tower reply`), the decisions it
// needs (`tower ask`) and the crew's seats. Worker chatter stays between the agents.
// Messages typed here go to the lead verbatim (`tower say`).
//
// BOARD shows the crew's project strips (docs/strips.md) as flight strips in bays;
// moves, notes and new strips go through `tower strip … --by human`.
//
// All state lives in `tower root` (one folder per crew, plus projects/<pid>/strips)
// and is written only by the tower CLI; this mod reads and watches it.
//
// board.js, card.js, chat.js and ui.js are copies of mod/shared/ (tower-home and tower-strip use them too).

import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { props, closeOverlay, focused, spaces, watchFolder, checking, nextCommand } from "herdr";
import * as fs from "fs/promises";
import { C, statusOf, code, tint, readJson, towerExec, label, button } from "./ui.js";
import { StripBoard } from "./board.js";
import { CrewChat } from "./chat.js";

export default class TowerDesk extends View {
  init(_props, cx) {
    this.root = null;
    this.crews = [];
    this.sel = props()?.crew ?? null; // crew name (TRAFFIC opens the desk on one)
    this.error = null;
    this.busy = false;
    this.view = props()?.strip ? "board" : props()?.view ?? "chat";
    this.handle = cx.focus_handle();
    this.chat = new CrewChat({ toast: true });
    this.board = new StripBoard({ handle: this.handle, owner: this });
    this.pendingStrip = props()?.strip ?? null; // TRAFFIC opens the desk on a strip: its dialog, once loaded
    if (checking()) return;

    cx.spawn(async (cx) => {
      const r = await towerExec(["root"]);
      if (r.code !== 0) {
        this.error = `tower CLI unavailable: ${(r.stderr || "").trim() || "not on PATH"}`;
        cx.notify();
        return;
      }
      this.root = r.stdout.trim();
      await this.load();
      cx.notify();
      for (;;) {
        try {
          await watchFolder(this.root); // recursive: projects/<pid>/strips is under it too
        } catch {
          await new Promise((res) => cx.timer.after(3000, () => res())); // watch refused: poll
        }
        await this.load();
        cx.notify();
      }
    });
    cx.spawn(async (cx) => {
      for (;;) {
        const c = await nextCommand();
        if (c === "focus") this.chat.focus();
        cx.notify();
      }
    });
  }

  async load() {
    const crews = [];
    for (const n of await fs.readdir(this.root).catch(() => [])) {
      const c = await readJson(`${this.root}/${n}/crew.json`);
      if (c?.name) crews.push(c);
    }
    crews.sort((a, b) => (b.updated_at ?? 0) - (a.updated_at ?? 0));
    this.crews = crews;
    if (!crews.some((c) => c.name === this.sel)) this.sel = this.pickCrew(crews);
    const crew = this.crew();
    // No `project` yet (older crew, first strip not filed) just means no strips.
    this.board.setScope({ project: crew?.project ?? null, path: crew?.cwd ?? null, crew: crew?.name ?? null });
    await this.board.load(this.root);
    if (this.pendingStrip && this.board.strips.some((s) => s.id === this.pendingStrip)) this.board.open(this.pendingStrip);
    this.pendingStrip = null;
    await this.chat.load(this.root, crew);
  }

  // The crew working in the focused space's folder, else the busiest one.
  pickCrew(crews) {
    const cwd = focused()?.cwd;
    const here = cwd && crews.find((c) => cwd === c.cwd || cwd.startsWith(c.cwd + "/"));
    return (here ?? crews[0])?.name ?? null;
  }

  crew() { return this.crews.find((c) => c.name === this.sel) ?? null; }

  openHere(cx) {
    const f = focused();
    const space = spaces().find((s) => s.id === f?.space);
    const folder = f?.cwd ?? space?.folder;
    if (!folder) { this.error = "focus a terminal in the project first"; cx.notify(); return; }
    const args = ["up", "--cwd", folder];
    if (space && !space.machine) args.push("--space", space.id);
    cx.spawn(async (cx) => {
      this.busy = true; this.error = null; cx.notify();
      const r = await towerExec(args);
      this.busy = false;
      if (r.code !== 0) this.error = (r.stderr || r.stdout || "tower failed").trim();
      else { this.sel = null; await this.load(); }
      cx.notify();
    });
  }

  // ---- view

  header() {
    const crew = this.crew();
    const overlay = props()?.overlay;
    const lead = crew?.lead ? statusOf(crew.lead) : null;
    // flex_none: a tall body must never squeeze the header to nothing and paint over it.
    return h_flex().h(34).flex_none().px(12).gap(10).items_center().bg(C.panel).border_b_1().border_color(C.edge)
      .child(div().text_size(13).font_bold().text_color(C.lime).child("TWR"))
      .children(this.crews.map((c) => div().id(`crew-${c.name}`).px(6).py(2).text_size(11).cursor_pointer()
        .text_color(c.name === this.sel ? C.bg : C.map).when(c.name === this.sel, (el) => el.bg(C.map))
        .on_click((_e, cx) => { this.sel = c.name; this.chat.answering = null; cx.spawn(async (cx) => { await this.load(); cx.notify(); }); })
        .child(c.name.toUpperCase())))
      .child(button("crew-new", "+ open here", C.dimGrey, (_e, cx) => this.openHere(cx)))
      .child(div().flex_1())
      .when(Boolean(crew && this.error), (el) => el.child(div().min_w(0).truncate().text_size(11).text_color(C.red).child(this.error)))
      .when(Boolean(crew), (el) => el.child(h_flex().gap(0)
        .children(["chat", "board"].map((v) => div().id(`view-${v}`).px(8).py(2).text_size(11).font_semibold().cursor_pointer()
          .border_1().border_color(C.edge)
          .text_color(this.view === v ? C.bg : C.grey).when(this.view === v, (b) => b.bg(C.lime))
          .on_click((_e, cx) => { this.view = v; cx.notify(); })
          .child(v === "board" ? `BOARD ${this.board.liveCount() || ""}`.trim() : "CHAT")))))
      .when(Boolean(crew), (el) => el.child(label(`LEAD ${crew.lead ?? "-"} ${code(lead)}`, tint(lead))))
      .when(Boolean(overlay), (el) => el.child(button("close", "✕", C.grey, () => closeOverlay(overlay))));
  }

  render() {
    const crew = this.crew();
    const left = v_flex().w(320).h_full().p(10).gap(16).border_r_1().border_color(C.edge).overflow_y_scrollbar()
      .child(this.chat.clearances())
      .child(this.chat.seats());

    const body = crew && this.view === "board"
      ? this.board.view()
      : crew
      // items_stretch: h_flex centres its children vertically by default, which left the
      // conversation at its full content height, spilling over the header and off the bottom.
      ? h_flex().flex_1().min_h(0).items_stretch().child(left).child(this.chat.conversation())
      : v_flex().flex_1().items_center().justify_center().gap(10)
        .child(div().text_size(16).font_bold().text_color(C.dimGrey).child("NO TRAFFIC"))
        .when(Boolean(this.error), (el) => el.child(div().text_size(11.5).text_color(C.red).child(this.error)))
        .child(button("open", "open tower in focused project", C.lime, (_e, cx) => this.openHere(cx)));

    return v_flex().id("tower-desk").size_full().overflow_hidden().bg(C.bg).track_focus(this.handle)
      .on_key_down((e, cx) => {
        if (e.key !== "escape") return;
        const done = (this.view === "board" && this.board.escape()) || this.chat.escape();
        if (!done) return;
        cx.notify(); cx.stop_propagation();
      })
      .child(this.header()).child(body);
  }

  async close() { this.chat.release(); this.board.release(); }
}
