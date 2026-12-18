// One strip up close, shared through mod/shared/ and drawn by the tower-strip
// overlay: the detail (brief, done_when, why + move, note, log) or the new-strip
// form. Reads <root>/projects/<project>/strips/<id>.json; every write is
// `tower strip … --by human` (see stripCli).

import { div } from "gpui-kit";
import { v_flex, h_flex, TextareaState, Textarea, InputState, Input, TextView } from "gpui-base";
import { C, hhmm, readJson, towerExec, label, button } from "./ui.js";

export const BAYS = ["pending", "active", "hold", "handoff", "cleared"];
const EDGE = { pending: C.dimGrey, active: C.lime, hold: C.orange, handoff: C.map, cleared: C.dimGreen };
export const edgeOf = (bay) => EDGE[bay] ?? C.dimGrey;

// `tower strip <verb> [--crew C] --by human <rest>`, run from the project folder so a
// crewless project still resolves. Scope: { crew?, path? }. Never throws.
export function stripCli({ crew, path }, verb, rest) {
  const args = ["strip", verb, ...(crew ? ["--crew", crew] : []), "--by", "human", ...rest];
  return towerExec(args, path ? { cwd: path } : {});
}

export class StripCard {
  // scope: { crew, project, path }; id: the strip shown (null with `composing`).
  // `owner`: the host view, for tasks. Construct in init(): text states need a live host call.
  constructor({ scope, id = null, composing = false, hold = false, owner = null }) {
    this.scope = scope;
    this.id = id;
    this.composing = composing;
    this.holdAsk = hold; // came from a drop on HOLD: say why, then HOLD
    this.owner = owner;
    this.strip = null;
    this.loaded = false;
    this.busy = false;
    this.error = null;
    this.why = InputState.new({ placeholder: "why (optional, goes in the log)" });
    this.note = TextareaState.new({ placeholder: "Add a note to the strip…", rows: 2 });
    this.note.set_auto_grow(2, 6);
    this.note.on("submit", (_e, cx) => this.addNote(cx));
    this.newTitle = InputState.new({ placeholder: "Title" });
    this.newBrief = TextareaState.new({ placeholder: "Brief: what to do, files, context (markdown)", rows: 5 });
    this.newBrief.set_auto_grow(4, 12);
    this.newDone = InputState.new({ placeholder: "Done when… (optional)" });
  }

  async load(root) {
    this.root = root ?? this.root;
    const { project } = this.scope;
    if (this.id && project && this.root) this.strip = await readJson(`${this.root}/projects/${project}/strips/${this.id}.json`);
    this.loaded = true;
  }

  release() { for (const st of [this.why, this.note, this.newTitle, this.newBrief, this.newDone]) st.release(); }

  spawn(cx, body) { return cx.spawn(body, this.owner ? { owner: this.owner } : undefined); }

  async run(cx, verb, rest) {
    this.busy = true; this.error = null; cx.notify();
    const r = await stripCli(this.scope, verb, rest);
    this.busy = false;
    if (r.code !== 0) this.error = (r.stderr || r.stdout || "tower failed").trim();
    else await this.load();
    cx.notify();
    return r.code === 0 ? r : null;
  }

  move(cx, bay) {
    const s = this.strip;
    if (!s || this.busy) return;
    const why = this.why.value().trim();
    this.holdAsk = false;
    this.spawn(cx, async (cx) => {
      if (await this.run(cx, "move", [...(why ? [`--why=${why}`] : []), "--", s.id, bay])) { this.why.set_value(""); cx.notify(); }
    });
  }

  addNote(cx) {
    const s = this.strip;
    const text = this.note.value().trim();
    if (!s || !text || this.busy) return;
    this.spawn(cx, async (cx) => { if (await this.run(cx, "note", ["--", s.id, text])) { this.note.set_value(""); cx.notify(); } });
  }

  // Files the strip; `done(id)` gets the new id (or null if it couldn't be read).
  file(cx, done) {
    const title = this.newTitle.value().trim();
    if (!title) { this.error = "a strip needs a title"; cx.notify(); return; }
    if (this.busy) return;
    const brief = this.newBrief.value().trim(), doneWhen = this.newDone.value().trim();
    const rest = [];
    if (brief && brief !== "-") rest.push(`--brief=${brief}`); // "-" would mean stdin
    if (doneWhen) rest.push(`--done-when=${doneWhen}`);
    rest.push("--", title);
    this.spawn(cx, async (cx) => {
      const r = await this.run(cx, "new", rest);
      if (!r) return;
      for (const st of [this.newTitle, this.newBrief, this.newDone]) st.set_value("");
      done?.(r.stdout.trim().split(/\s+/).find((w) => /^S\d+$/.test(w)) ?? null, cx);
    });
  }

  // ---- view. `close(cx)` is the ✕.

  errorLine() {
    return this.error ? div().text_size(11.5).text_color(C.red).child(this.error) : null;
  }

  detail(close) {
    const s = this.strip;
    if (!s) {
      return v_flex().p(14).gap(10)
        .child(h_flex().items_center().child(label(this.id ?? "strip", C.lime)).child(div().flex_1())
          .child(button("strip-close", "✕", C.grey, close)))
        .child(div().text_size(12).text_color(C.dimGrey).child(this.loaded ? "no such strip (moved projects, or not filed yet)" : "loading…"));
    }
    const md = (key, text) => div().text_size(12.5).text_color(C.white).child(TextView.markdown(key, text).selectable(true));
    const err = this.errorLine();
    return v_flex().id("strip-detail").size_full().p(14).gap(10).overflow_y_scrollbar()
      .child(h_flex().gap(8).items_center()
        .child(div().w(4).h(18).bg(edgeOf(s.bay)))
        .child(div().text_size(13).font_bold().text_color(C.lime).child(s.id))
        .child(label(s.bay, edgeOf(s.bay)))
        .child(label(s.seat ? `${s.seat}${s.crew && s.crew !== this.scope.crew ? ` @${s.crew}` : ""}` : "unassigned", s.seat ? C.map : C.dimGrey))
        .child(div().flex_1())
        .child(button("strip-close", "✕", C.grey, close)))
      .child(div().text_size(15).font_bold().text_color(C.white).child(s.title))
      .when(Boolean(err), (el) => el.child(err))
      .child(label("brief"))
      .child(s.brief ? md(`sb-${s.id}-${s.updated_at}`, s.brief) : div().text_size(11.5).text_color(C.dimGrey).child("NIL"))
      .when(Boolean(s.done_when), (el) => el.child(label("done when")).child(md(`sd-${s.id}-${s.updated_at}`, s.done_when)))
      .child(label(this.holdAsk ? "hold: say why, then HOLD" : "move to", this.holdAsk ? C.orange : C.grey))
      .child(div().border_1().border_color(this.holdAsk ? C.orange : C.edge).bg(C.bg).p(4).text_size(12).text_color(C.white).child(Input.new(this.why)))
      .child(h_flex().gap(6).flex_wrap()
        .children(BAYS.filter((b) => b !== s.bay).map((b) => button(`mv-${b}`, this.busy ? `${b}…` : b, edgeOf(b), (_e, cx) => this.move(cx, b))
          .when(this.holdAsk && b === "hold", (el) => el.bg(C.orange + "33")))))
      .child(label("note"))
      .child(h_flex().gap(6).items_end()
        .child(div().flex_1().border_1().border_color(C.edge).bg(C.bg).p(4).text_size(12.5).text_color(C.white).child(Textarea.new(this.note)))
        .child(button("note-send", this.busy ? "…" : "note", C.map, (_e, cx) => this.addNote(cx))))
      .child(label(`log ${s.log?.length || ""}`))
      .children([...(s.log ?? [])].reverse().map((e, i) => v_flex().id(`log-${s.id}-${i}`).gap(1).py(2)
        .child(h_flex().gap(6)
          .child(label(hhmm(e.ts), C.dimGrey))
          .child(label(e.by ?? "?", e.by === "human" ? C.map : e.by === "lead" ? C.lime : C.grey))
          .when(Boolean(e.bay), (el) => el.child(label(`→ ${e.bay}`, edgeOf(e.bay)))))
        .when(Boolean(e.text), (el) => el.child(div().text_size(12).text_color(C.grey).child(e.text)))));
  }

  newForm(close, filed) {
    const field = (el) => div().border_1().border_color(C.edge).bg(C.bg).p(6).text_size(12.5).text_color(C.white).child(el);
    const err = this.errorLine();
    return v_flex().id("strip-new-form").size_full().p(14).gap(8).overflow_y_scrollbar()
      .child(h_flex().items_center().child(label("new strip", C.lime)).child(div().flex_1())
        .child(button("new-close", "✕", C.grey, close)))
      .child(field(Input.new(this.newTitle)))
      .child(field(Textarea.new(this.newBrief)))
      .child(field(Input.new(this.newDone)))
      .when(Boolean(err), (el) => el.child(err))
      .child(div().text_size(11).text_color(C.dimGrey).child(`filed to PENDING${this.scope.crew ? "; the lead hears about it" : ""}`))
      .child(h_flex().child(button("new-file", this.busy ? "…" : "file strip", C.lime, (_e, cx) => this.file(cx, filed))));
  }
}
