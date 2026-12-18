// The strip board (docs/strips.md), shared by tower-desk and tower-home: bays as
// columns (or stacked lanes when narrow), flight strips with a coloured status
// edge, and drag-and-drop between bays. A strip's detail and the new-strip form
// open in the tower-strip overlay (a Herdr dialog; window.open_dialog isn't
// available in Herdr windows), which draws them with card.js.
// Reads <tower root>/projects/<pid>/strips; every write is `tower strip … --by human`.

import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { openOverlay } from "herdr";
import * as fs from "fs/promises";
import { C, hhmm, readJson, label, button } from "./ui.js";
import { BAYS, edgeOf, stripCli } from "./card.js";

export { BAYS, edgeOf };
const STRIP_FILE = /^S\d+\.json$/; // the CLI's tmp files (.new-*.tmp) share the folder
const stripNum = (s) => Number(String(s.id).replace(/\D/g, "")) || 0;
const MAX_CLEARED = 30; // cleared strips pile up forever; show the newest
const NARROW = 900; // below this the board stacks its bays as lanes
const DRAG_SLOP = 4; // px of movement before a press on a strip becomes a drag
// The tower-strip overlay: wide enough for a brief, most of the window tall.
const STRIP_OVERLAY = { mod: "tower-strip", kind: "dialog", width: 680, height: 0.82 };

export class StripBoard {
  // `handle`: the host view's focus handle (Esc reaches the host while dragging).
  // `owner`: the host view, which owns the board's CLI tasks.
  constructor({ handle, owner }) {
    this.handle = handle;
    this.owner = owner;
    this.root = null;
    this.scope = { project: null, path: null, crew: null };
    this.strips = [];
    this.width = 1200; // the board's own width, from on_size_change
    this.busy = false;
    this.error = null;
    // Drag a strip between bays. gpui-kit has no in-app drag payload, so it's hand-rolled:
    // { id, from, x0, y0, x, y (board-local), live } armed on press, live past DRAG_SLOP.
    this.drag = null;
    this.overBay = null; // bay column/lane under the pointer
    this.swallowClick = false; // the click that ends a drag isn't an "open detail"
  }

  // Which project the board shows, and how the CLI reaches it: `--crew` when there
  // is one, else the project's folder as cwd (the CLI resolves the project from it).
  setScope({ project = null, path = null, crew = null }) {
    if (project !== this.scope.project) { this.strips = []; this.drag = null; this.error = null; }
    this.scope = { project, path, crew };
  }

  async load(root) {
    this.root = root ?? this.root;
    const p = this.scope.project;
    const dir = this.root && p ? `${this.root}/projects/${p}/strips` : null;
    const files = dir ? await fs.readdir(dir).catch(() => []) : [];
    const ss = [];
    for (const f of files) if (STRIP_FILE.test(f)) { const s = await readJson(`${dir}/${f}`); if (s?.id) ss.push(s); }
    ss.sort((a, b) => stripNum(a) - stripNum(b));
    if (p !== this.scope.project) return; // scope changed under us
    this.strips = ss;
  }

  liveCount() { return this.strips.filter((s) => s.bay !== "cleared").length; }

  // ---- the tower-strip overlay (detail, hold-ask, new form)

  overlay(extra) {
    const { crew, project, path } = this.scope;
    openOverlay({ ...STRIP_OVERLAY, props: { crew, project, path, ...extra } });
  }

  // Opens strip `id`. `hold`: a drop on HOLD, so the overlay asks why first.
  open(id, { hold = false } = {}) { this.overlay(hold ? { strip: id, hold: true } : { strip: id }); }
  newStrip() { this.overlay({ new: true }); }

  // Esc from the host: cancel a drag. True if handled. (Herdr's Esc closes the overlay itself.)
  escape() {
    if (!this.drag) return false;
    this.drag = null; this.swallowClick = true;
    return true;
  }

  release() {}

  // A drag's move: straight to the CLI, the board redraws when it's done.
  move(cx, s, bay) {
    cx.spawn(async (cx) => {
      this.busy = true; this.error = null; cx.notify();
      const r = await stripCli(this.scope, "move", ["--", s.id, bay]);
      this.busy = false;
      if (r.code !== 0) this.error = (r.stderr || r.stdout || "tower failed").trim();
      else await this.load();
      cx.notify();
    }, this.owner ? { owner: this.owner } : undefined);
  }

  pick(id, cx) {
    if (this.swallowClick || this.drag?.live) { this.swallowClick = false; return; }
    this.open(id);
    cx.notify();
  }

  // ---- drag

  armDrag(s, e) {
    this.swallowClick = false;
    const p = e.local_position ?? e.position;
    this.drag = { id: s.id, from: s.bay, x0: e.position.x, y0: e.position.y, x: p.x, y: p.y, live: false };
  }

  // Board root, every pointer move: follow the pointer, go live past the slop.
  dragMove(e, cx) {
    const d = this.drag;
    if (!d) return;
    if (!e.pressed_button) { this.drag = null; if (d.live) cx.notify(); return; } // released outside the window
    d.x = e.local_position.x; d.y = e.local_position.y;
    if (!d.live && Math.hypot(e.position.x - d.x0, e.position.y - d.y0) >= DRAG_SLOP) {
      d.live = true;
      this.handle?.focus(); // so Esc reaches the host
    }
    if (d.live) cx.notify();
  }

  // A release: on a bay drops there, anywhere else cancels. Bays and the board root both
  // call this; whichever hears the release first wins.
  dragEnd(bay, cx) {
    const d = this.drag;
    if (!d) return;
    this.drag = null;
    if (!d.live) return; // a plain click: on_click opens the detail
    this.swallowClick = true;
    cx.notify();
    const s = this.strips.find((x) => x.id === d.id);
    if (!bay || !s || bay === s.bay) return;
    if (bay === "hold") {
      // Hold wants a reason: open the strip with the why box focused instead of moving silently.
      this.open(s.id, { hold: true });
      return;
    }
    this.move(cx, s, bay); // a drag carries no why
  }

  // Bays (columns or lanes) track hover and accept drops.
  dropTarget(el, bay) {
    const hot = this.drag?.live && this.overBay === bay && bay !== this.drag.from;
    return el
      .on_hover((over, cx) => {
        if (over) this.overBay = bay; else if (this.overBay === bay) this.overBay = null;
        if (this.drag?.live) cx.notify();
      })
      .on_mouse_up("left", (_e, cx) => this.dragEnd(bay, cx))
      .when(Boolean(hot), (b) => b.bg(edgeOf(bay) + "22"));
  }

  ghost() {
    const d = this.drag;
    const s = d?.live && this.strips.find((x) => x.id === d.id);
    if (!s) return null;
    const to = this.overBay && this.overBay !== s.bay ? this.overBay : null;
    // Offset from the pointer so the ghost never sits under it and steals the bays' hover.
    return h_flex().id("drag-ghost").absolute().left(d.x + 14).top(d.y + 10).w(230).h(26).items_stretch()
      .bg(C.panel).border_1().border_color(to ? edgeOf(to) : C.orange).opacity(0.92).shadow_lg()
      .child(div().w(4).flex_none().bg(edgeOf(to ?? s.bay)))
      .child(h_flex().flex_1().min_w(0).px(8).gap(8).items_center()
        .child(div().flex_none().text_size(11).font_bold().text_color(C.lime).child(s.id))
        .child(div().flex_1().min_w(0).truncate().text_size(12).text_color(C.white).child(s.title))
        .when(Boolean(to), (el) => el.child(div().flex_none().text_size(10).font_semibold().text_color(edgeOf(to))
          .child(`→ ${to}`.toUpperCase()))));
  }

  // ---- view

  // One flight strip: coloured status edge, then id / seat over the title.
  stripEl(s, compact) {
    const last = s.log?.[s.log.length - 1];
    const seat = div().flex_none().text_size(10.5).font_semibold().text_color(s.seat ? C.map : C.dimGrey)
      .child((s.seat ?? "—").toUpperCase());
    const base = h_flex().id(`s-${s.id}`).flex_none().items_stretch().bg(C.panel).border_1()
      .border_color(C.edge).cursor_pointer().hover((el) => el.bg(C.edge))
      .tooltip(`${s.id} · ${s.bay}${s.seat ? ` · ${s.seat}` : ""}`)
      .on_mouse_down("left", (e) => this.armDrag(s, e))
      .on_click((_e, cx) => this.pick(s.id, cx))
      .when(Boolean(this.drag?.live && this.drag.id === s.id), (el) => el.opacity(0.35))
      .child(div().w(4).flex_none().bg(edgeOf(s.bay)));
    if (compact) {
      return base.h(26).child(h_flex().flex_1().min_w(0).px(8).gap(8).items_center()
        .child(div().w(34).flex_none().text_size(11).font_bold().text_color(C.lime).child(s.id))
        .child(div().flex_1().min_w(0).truncate().text_size(12).text_color(s.bay === "cleared" ? C.grey : C.white).child(s.title))
        .child(seat));
    }
    return base.child(v_flex().flex_1().min_w(0).px(8).py(5).gap(3)
      .child(h_flex().gap(6).items_center()
        .child(div().text_size(11).font_bold().text_color(C.lime).child(s.id))
        .child(div().flex_1())
        .child(seat))
      .child(div().text_size(12.5).text_color(s.bay === "cleared" ? C.grey : C.white).child(s.title))
      // A held strip says why: the log's latest word, in the hold colour.
      .when(s.bay === "hold" && Boolean(last?.text), (el) => el.child(div().text_size(11).text_color(C.orange).truncate().child(last.text)))
      .when(Boolean(s.updated_at), (el) => el.child(div().text_size(10).text_color(C.dimGrey).child(hhmm(s.updated_at)))));
  }

  bayStrips(bay) {
    const ss = this.strips.filter((s) => s.bay === bay);
    if (bay !== "cleared") return { shown: ss, more: 0, n: ss.length };
    ss.sort((a, b) => (b.updated_at ?? 0) - (a.updated_at ?? 0));
    return { shown: ss.slice(0, MAX_CLEARED), more: Math.max(0, ss.length - MAX_CLEARED), n: ss.length };
  }

  bayLabel(bay, n) {
    return h_flex().gap(6).items_center().flex_none()
      .child(div().w(8).h(8).bg(edgeOf(bay)))
      .child(label(`${bay} ${n || ""}`, n ? C.white : C.grey));
  }

  // Wide: bays as columns. Narrow: bays as stacked lanes of one-line strips.
  bays(narrow) {
    const bays = BAYS.map((bay) => ({ bay, ...this.bayStrips(bay) }));
    const nil = () => div().text_size(11).text_color(C.dimGrey).child("NIL");
    const more = (n) => div().text_size(10.5).text_color(C.dimGrey).child(`+${n} older`);
    if (narrow) {
      return v_flex().id("board").flex_1().min_w(0).min_h(0).p(10).gap(12).overflow_y_scrollbar()
        .children(bays.map(({ bay, shown, more: m, n }) => this.dropTarget(v_flex().id(`lane-${bay}`).gap(3).p(2).flex_none(), bay)
          .child(this.bayLabel(bay, n))
          .children(shown.length ? shown.map((s) => this.stripEl(s, true)) : [nil()])
          .when(m > 0, (el) => el.child(more(m)))));
    }
    return h_flex().flex_1().min_w(0).min_h(0).items_stretch()
      .children(bays.map(({ bay, shown, more: m, n }, i) => this.dropTarget(v_flex().id(`bay-${bay}`).flex_1().min_w(0).h_full().p(8).gap(6)
        .when(i > 0, (el) => el.border_l_1().border_color(C.edge)).overflow_y_scrollbar(), bay)
        .child(this.bayLabel(bay, n))
        .children(shown.length ? shown.map((s) => this.stripEl(s, false)) : [nil()])
        .when(m > 0, (el) => el.child(more(m)))));
  }

  // The whole board: a tool bar over the bays. Sizes itself from its own width.
  view() {
    const narrow = this.width < NARROW;
    const tools = h_flex().h(32).px(10).gap(8).items_center().flex_none().border_b_1().border_color(C.edge).bg(C.panel)
      .child(label(`strips ${this.scope.project ?? "· none yet"}`, C.grey))
      .child(div().flex_1())
      .when(Boolean(this.error), (el) => el.child(div().min_w(0).truncate().text_size(11).text_color(C.red).child(this.error)))
      .child(button("strip-new", this.busy ? "…" : "+ new strip", C.lime, (_e, cx) => { this.newStrip(); cx.notify(); }));
    const ghost = this.ghost();
    return v_flex().id("board-root").relative().flex_1().min_h(0).min_w(0)
      .on_size_change((size, cx) => {
        if (Math.abs(size.width - this.width) >= 1) { this.width = size.width; cx.notify(); }
      })
      .on_window_mouse_move((e, cx) => this.dragMove(e, cx))
      .on_window_mouse_up("left", (_e, cx) => this.dragEnd(this.drag?.live ? this.overBay : null, cx))
      .child(tools).child(h_flex().flex_1().min_h(0).items_stretch().child(this.bays(narrow)))
      .when(Boolean(ghost), (el) => el.child(ghost));
  }
}
