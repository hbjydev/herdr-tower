// A crew's conversation with the person, shared by tower-desk and tower-home: what
// the lead says (`tower reply`), the decisions it needs (`tower ask`) and the crew's
// seats. Messages typed here go to the lead verbatim (`tower say` / `tower answer`).

import { div } from "gpui-kit";
import { v_flex, h_flex, TextareaState, Textarea, TextView, ScrollHandle } from "gpui-base";
import { run, notify } from "herdr";
import * as fs from "fs/promises";
import { C, hhmm, statusOf, code, tint, readJson, towerExec, label, button } from "./ui.js";

const MAX_LINES = 400;

export class CrewChat {
  // `toast`: raise a toast for each new open decision (the desk does; it opens the desk).
  // Construct in init(): the text state needs a live host call.
  constructor({ toast = false } = {}) {
    this.toast = toast;
    this.crew = null; // crew.json of the crew shown
    this.chat = [];
    this.decisions = [];
    this.answering = null; // decision id the composer answers
    this.busy = false;
    this.error = null;
    this.seen = null; // "<crew>/<id>" of open decisions, after the first load
    this.scroll = ScrollHandle.new();
    // Pinned to the newest line until the person wheels up; a wheel back down to the
    // end, sending, or switching crews pins it again. Intent, not geometry: a render
    // can't tell "scrolled up" from "content grew since the last layout".
    this.stick = true;
    this.checkEnd = false; // a wheel-down asked: re-pin if that reached the end
    this.box = TextareaState.new({ placeholder: "Message the lead…", rows: 3 });
    this.box.set_auto_grow(2, 8);
    this.box.on("submit", (_e, cx) => this.send(cx));
  }

  open() { return this.decisions.filter((d) => !d.answer); }
  focus() { this.box.focus(); }
  release() { this.box.release(); }

  async load(root, crew) {
    if (crew?.name !== this.crew?.name) { this.chat = []; this.decisions = []; this.answering = null; this.stick = true; }
    this.crew = crew;
    if (!crew || !root) { this.chat = []; this.decisions = []; return; }
    const dir = `${root}/${crew.name}`;
    const text = await fs.readFile(`${dir}/chat.jsonl`, "utf8").catch(() => "");
    this.chat = text.split("\n").filter(Boolean).slice(-MAX_LINES).flatMap((l) => {
      try { return [JSON.parse(l)]; } catch { return []; }
    });
    const ds = [];
    for (const f of await fs.readdir(`${dir}/decisions`).catch(() => [])) {
      if (f.endsWith(".json")) { const d = await readJson(`${dir}/decisions/${f}`); if (d?.id) ds.push(d); }
    }
    ds.sort((a, b) => a.asked_at - b.asked_at);
    this.decisions = ds;
    if (this.answering && !ds.some((d) => d.id === this.answering && !d.answer)) this.answering = null;

    // A new open card gets a toast, so it's seen from anywhere in the app.
    const open = this.open();
    if (this.toast && this.seen) {
      for (const d of open) if (!this.seen.has(`${crew.name}/${d.id}`)) {
        notify({ title: `TWR ${crew.name.toUpperCase()}: CLEARANCE ${d.id.toUpperCase()}`, body: d.question, level: "warning",
          action: { name: "mod.open", args: { name: "tower-desk" } } });
      }
    }
    this.seen = new Set([...(this.seen ?? []), ...open.map((d) => `${crew.name}/${d.id}`)]);
  }

  atEnd() {
    const o = this.scroll.offset(), v = this.scroll.viewport_size(), c = this.scroll.content_size();
    return c.height === 0 || o.y + v.height >= c.height - 1;
  }

  async tower(cx, args) {
    this.busy = true; this.error = null; cx.notify();
    const r = await towerExec(args);
    this.busy = false;
    if (r.code !== 0) this.error = (r.stderr || r.stdout || "tower failed").trim();
    cx.notify();
    return r.code === 0 ? r : null;
  }

  send(cx) {
    const text = this.box.value().trim();
    const crew = this.crew;
    if (!text || !crew || this.busy) return;
    const args = this.answering ? ["answer", "--crew", crew.name, this.answering, text] : ["say", "--crew", crew.name, text];
    cx.spawn(async (cx) => {
      if (await this.tower(cx, args)) { this.box.set_value(""); this.answering = null; this.stick = true; cx.notify(); }
    });
  }

  answer(cx, d, option) {
    cx.spawn(async (cx) => { await this.tower(cx, ["answer", "--crew", this.crew.name, d.id, option]); });
  }

  // Esc from the host: stop answering. True if handled.
  escape() {
    if (!this.answering) return false;
    this.answering = null;
    return true;
  }

  // ---- view

  decisionCard(d) {
    const answering = this.answering === d.id;
    return v_flex().id(`d-${d.id}`).p(8).gap(6).border_1().border_color(answering ? C.orange : C.edge).bg(C.panel)
      .child(h_flex().gap(6).child(label(`CLR ${d.id}`, C.orange)).child(div().flex_1())
        .child(label(hhmm(d.asked_at), C.dimGrey)))
      .child(div().text_size(12.5).text_color(C.white).child(d.question))
      .when(Boolean(d.why), (el) => el.child(div().text_size(11.5).text_color(C.grey).child(d.why)))
      // One option per line at the card's width: long options wrap instead of running off the card.
      .child(v_flex().gap(4)
        .children(d.options.map((o, i) => button(`d-${d.id}-${i}`, `${i + 1} ${o}`, C.lime, (_e, cx) => this.answer(cx, d, o))
          .w_full().line_height("16px")))
        .child(h_flex().child(button(`d-${d.id}-free`, answering ? "typing…" : "other", C.orange, (_e, cx) => {
          this.answering = answering ? null : d.id; this.box.focus(); cx.notify();
        }))));
  }

  // The open decision cards, or NIL.
  clearances() {
    const open = this.open();
    return v_flex().flex_none().gap(8)
      .child(label(`clearances ${open.length || ""}`, open.length ? C.orange : C.grey))
      .children(open.length ? open.map((d) => this.decisionCard(d)) : [div().text_size(11.5).text_color(C.dimGrey).child("NIL")]);
  }

  seats() {
    const seats = Object.entries(this.crew?.seats ?? {});
    // The lead heads the list so its terminal is one click away, like a seat's.
    const lead = this.crew?.lead ? [["lead", { address: this.crew.lead, task: "your lead: chat goes here" }]] : [];
    const rows = [...lead, ...seats];
    return v_flex().flex_none().gap(2)
      .child(label(`seats ${seats.length}`))
      .children(rows.map(([seat, s]) => {
        const st = statusOf(s.address);
        const row = h_flex().id(`seat-${seat}`).flex_none().px(6).py(3).gap(8).items_center().cursor_pointer().hover((el) => el.bg(C.edge))
          .on_click(() => run("terminal.peek", { terminal: s.address }))
          .child(div().w(34).text_size(11).font_bold().text_color(tint(st)).child(st === "blocked" ? "STCA" : code(st)))
          .child(div().w(70).text_size(11.5).text_color(C.lime).truncate().child(seat.toUpperCase()))
          .child(div().flex_1().text_size(11).text_color(C.grey).truncate().child((s.task ?? "").split("\n")[0]));
        return st === "blocked" ? row.loop("opacity", { from: 0.35, to: 1, period: 900 }) : row;
      }));
  }

  message(m, i) {
    const who = { human: ["YOU", C.map], lead: ["LEAD", C.lime], system: ["SYS", C.dimGrey] }[m.from] ?? [m.from, C.grey];
    return v_flex().gap(3).py(6)
      .child(h_flex().gap(8).child(label(who[0], who[1])).child(label(hhmm(m.ts), C.dimGrey))
        .when(Boolean(m.decision), (el) => el.child(label(`→ CLR ${m.decision}`, C.orange))))
      .child(div().text_size(13).text_color(m.from === "system" ? C.grey : C.white)
        .child(TextView.markdown(`m-${i}-${m.ts}`, m.text).selectable(true)));
  }

  // Transcript over the composer; fills its parent.
  conversation() {
    if (this.checkEnd) { this.checkEnd = false; if (this.atEnd()) this.stick = true; }
    // The transcript's direct children: the messages, then an empty end mark. Revealing
    // the mark lands on the true bottom even when the last message is taller than the view.
    if (this.stick && this.chat.length) this.scroll.scroll_to_item(1);
    const transcript = v_flex().id("transcript").flex_1().min_h(0).px(14).py(8).overflow_y_scrollbar().track_scroll(this.scroll)
      .on_scroll_wheel((e, cx) => {
        if (e.delta.y > 0) this.stick = false; // wheel up: reading history
        else if (e.delta.y < 0 && !this.stick) this.checkEnd = true;
        cx.notify();
      })
      // Markdown settles after the first layout and new lines arrive: re-pin when the content grows.
      .child(v_flex().id("transcript-lines").flex_none()
        .on_size_change((size, cx) => { if (size.height !== this.linesH) { this.linesH = size.height; if (this.stick) cx.notify(); } })
        .children(this.chat.map((m, i) => this.message(m, i))))
      .child(div().id("transcript-end").h(1).flex_none());
    const composer = v_flex().flex_none().p(10).gap(6).border_t_1().border_color(C.edge).bg(C.panel)
      .when(Boolean(this.answering), (el) => el.child(label(`answering clr ${this.answering} (esc to cancel)`, C.orange)))
      .when(Boolean(this.error), (el) => el.child(div().text_size(11.5).text_color(C.red).child(this.error)))
      .child(h_flex().gap(8).items_end()
        .child(div().flex_1().border_1().border_color(this.answering ? C.orange : C.edge).bg(C.bg).p(6).text_size(13).text_color(C.white)
          .child(Textarea.new(this.box)))
        .child(button("send", this.busy ? "…" : "send", C.map, (_e, cx) => this.send(cx))));
    return v_flex().flex_1().min_h(0).min_w(0).child(transcript).child(composer);
  }
}
