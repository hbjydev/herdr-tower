// Tower strip: one strip up close, as a Herdr dialog over the board (desk or home).
//
// Opened by board.js with openOverlay({ mod: "tower-strip", kind: "dialog", props }):
//   { crew?, project, path, strip: "S3" }          the strip's detail
//   { …, strip: "S3", hold: true }                 a drop on HOLD: say why, then HOLD
//   { crew?, project, path, new: true }            the new-strip form
// Draws card.js (a copy of mod/shared/, like board.js, chat.js and ui.js), watches
// the strips folder so it follows changes live, and writes only through
// `tower strip … --by human`. Esc closes it (Herdr's dialog), as does ✕.

import { View, div } from "gpui-kit";
import { v_flex } from "gpui-base";
import { props, closeOverlay, watchFolder, checking, nextCommand } from "herdr";
import { C, readJson, towerExec } from "./ui.js";
import { StripCard, edgeOf } from "./card.js";

export default class TowerStrip extends View {
  init(_props, cx) {
    const p = props() ?? {};
    this.handle = cx.focus_handle();
    this.card = new StripCard({
      scope: { crew: p.crew ?? null, project: p.project ?? null, path: p.path ?? null },
      id: p.new ? null : p.strip ?? null,
      composing: Boolean(p.new),
      hold: Boolean(p.hold),
      owner: this,
    });
    this.focused = false; // put the keyboard in the right field once, after the first load
    if (checking()) return;

    cx.spawn(async (cx) => {
      const r = await towerExec(["root"]);
      if (r.code !== 0) { this.card.error = `tower CLI unavailable: ${(r.stderr || "").trim() || "not on PATH"}`; this.card.loaded = true; cx.notify(); return; }
      this.root = r.stdout.trim();
      await this.card.load(this.root);
      cx.notify();
      this.focusOnce(cx);
      for (;;) {
        // The strips folder when there is one (it's what we show), else the root.
        const dir = this.card.scope.project ? `${this.root}/projects/${this.card.scope.project}/strips` : this.root;
        try { await watchFolder(dir); }
        catch { await new Promise((res) => cx.timer.after(3000, () => res())); }
        await this.card.load();
        cx.notify();
      }
    });
    cx.spawn(async (cx) => {
      for (;;) {
        const c = await nextCommand();
        if (c === "focus") { this.focused = false; this.focusOnce(cx); }
        cx.notify();
      }
    });
  }

  focusOnce(cx) {
    if (this.focused) return;
    this.focused = true;
    const st = this.card.composing ? this.card.newTitle : this.card.holdAsk ? this.card.why : null;
    // After the dialog has drawn and taken the keyboard.
    cx.timer.after(30, () => { try { (st ?? this.handle).focus(); } catch {} });
  }

  dismiss() {
    const id = props()?.overlay;
    if (id) closeOverlay(id);
  }

  // Filed: the dialog turns into the new strip's detail.
  async filed(id, cx) {
    const card = this.card;
    if (!id) { this.dismiss(); return; }
    // A crew that had no project gets one on its first strip.
    if (!card.scope.project && card.scope.crew && this.root) {
      card.scope.project = (await readJson(`${this.root}/${card.scope.crew}/crew.json`))?.project ?? null;
    }
    card.id = id; card.composing = false; card.holdAsk = false; card.strip = null; card.loaded = false;
    await card.load();
    cx.notify();
  }

  render() {
    const card = this.card;
    const close = () => this.dismiss();
    return v_flex().id("tower-strip").size_full().bg(C.panel).text_color(C.white).track_focus(this.handle)
      // The bay's colour, inset from the frame's rounded edges so it can't poke past them.
      .child(div().flex_none().h(3).mx(14).mt(10).rounded(2)
        .bg(card.composing ? C.lime : card.holdAsk ? C.orange : card.strip ? edgeOf(card.strip.bay) : C.edge))
      .child(card.composing
        ? card.newForm(close, (id, cx) => { cx.spawn(async (cx) => { await this.filed(id, cx); }); })
        : card.detail(close));
  }

  // View.close: the app is closing this copy.
  async close() { this.card.release(); }
}
