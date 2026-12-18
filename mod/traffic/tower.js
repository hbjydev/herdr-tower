// Tower crews in TRAFFIC: each crew's lead and seats, with open clearances.
// Seats come from live terminals (labels tower.crew / tower.seat); crews and
// their decision cards and strips from `tower root`. Clicking a crew opens its desk;
// clicking a strip opens the desk's board on it.
import { div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { exec, agents, terminals, run, openOverlay, watchFolder } from "herdr";
import * as fs from "fs/promises";
import { toSheet } from "./sidebar.js";
import { mark, ink } from "./agents.js";

export const towerCrewOf = k => k?.labels?.["tower.crew"] || null;

// Strips worth seeing under a seat (docs/strips.md), with their edge colour and code.
const LIVE_BAYS = { active: ["ACT", t => t.working], hold: ["HLD", t => t.ansi3], handoff: ["HOF", t => t.ansi6] };
const stripNum = s => Number(String(s.id).replace(/\D/g, "")) || 0;

async function readJson(path) {
  try { return JSON.parse(await fs.readFile(path, "utf8")); } catch { return null; }
}

export class TowerTraffic {
  constructor(cx, live) {
    this.crews = [];
    this.folded = new Set();
    if (!live) return;
    cx.spawn(async cx => {
      const r = await exec("tower", ["root"]).catch(() => null);
      if (!r || r.code !== 0) return; // no tower CLI: TRAFFIC stays as it was
      this.root = r.stdout.trim();
      for (;;) {
        await this.load();
        cx.notify();
        try { await watchFolder(this.root); }
        catch { await new Promise(res => cx.timer.after(3000, () => res())); }
      }
    });
  }

  async load() {
    const crews = [];
    for (const n of await fs.readdir(this.root).catch(() => [])) {
      const c = await readJson(`${this.root}/${n}/crew.json`);
      if (!c?.name) continue;
      let open = 0;
      for (const f of await fs.readdir(`${this.root}/${n}/decisions`).catch(() => [])) {
        if (f.endsWith(".json") && !(await readJson(`${this.root}/${n}/decisions/${f}`))?.answer) open++;
      }
      // Strips live with the crew's project; keep the in-flight ones that a seat holds.
      const strips = [];
      const sdir = c.project ? `${this.root}/projects/${c.project}/strips` : null;
      for (const f of sdir ? await fs.readdir(sdir).catch(() => []) : []) {
        const s = /^S\d+\.json$/.test(f) ? await readJson(`${sdir}/${f}`) : null;
        if (s?.id && s.seat && LIVE_BAYS[s.bay] && (!s.crew || s.crew === c.name)) strips.push(s);
      }
      strips.sort((a, b) => stripNum(a) - stripNum(b));
      crews.push({ ...c, open, strips });
    }
    crews.sort((a, b) => a.name.localeCompare(b.name));
    this.crews = crews;
  }

  openDesk(crew, strip) {
    openOverlay({ mod: "tower-desk", kind: "dialog", width: 0.86, height: 0.86, props: strip ? { crew, strip } : { crew } });
  }

  // A seat's strip: indented under it, coloured edge like the agent strips, bay code on the right.
  stripRow(t, crew, s) {
    const [code, color] = LIVE_BAYS[s.bay];
    return h_flex().id(`twr-${crew}-strip-${s.id}`).h(20).pl(24).pr(8).gap(7).flex_none().items_center().rounded(0)
      .hover(el => el.bg(t.hover)).cursor_pointer()
      .tooltip(`${s.id} · ${s.bay} · open on the board`)
      .on_click(() => this.openDesk(crew, s.id))
      .child(div().w(3).h(14).flex_none().bg(color(t)))
      .child(div().w(24).flex_none().text_size(10.5).text_color(t.dim).child(s.id))
      .child(div().flex_1().min_w(0).truncate().text_size(11).text_color(s.bay === "active" ? t.muted : color(t))
        .child(String(s.title ?? "").toUpperCase()))
      .when(s.bay !== "active", el => el.child(div().flex_none().text_size(9.5).text_color(color(t)).child(code)));
  }

  seatRow(t, crew, seat, address, task, byAddr, agentBy) {
    const k = byAddr.get(address);
    const a = agentBy.get(address);
    const alive = k?.state === "live";
    // A live seat that reports no status (not an agent, or not yet) is "unknown", not gone.
    const status = !alive ? null : a?.status ?? (k.status === "done" ? "idle" : k.status || "unknown");
    const open = () => {
      if (a?.pane) { toSheet(); run("pane.focus", { pane: a.pane }); }
      else if (alive) run("terminal.peek", { terminal: address });
    };
    return h_flex().id(`twr-${crew}-${seat}`).h(26).pl(12).pr(8).gap(7).flex_none().items_center().rounded(0)
      .when(Boolean(a?.focused), el => el.bg(t.selected))
      .hover(s => s.bg(t.hover)).cursor_pointer().on_click(open)
      .tooltip(`${address}${task ? ` · ${task.split("\n")[0]}` : ""}`)
      .child(div().w(3).h(18).flex_none().bg(status ? ink(t, status) : t.dim))
      .child(div().w(64).flex_none().truncate().text_color(status === "blocked" ? t.blocked : status === "unknown" ? t.muted : status ? t.ansi11 : t.dim)
        .child(seat.toUpperCase()))
      .child(div().flex_1().min_w(0).truncate().text_size(11.5).text_color(t.dim)
        .child(alive ? (task ?? "").split("\n")[0].toUpperCase() : "GONE"))
      .child(mark(t, status ?? "none"));
  }

  rows(t) {
    if (!this.crews.length) return [];
    const byAddr = new Map(terminals().map(k => [k.address, k]));
    const agentBy = new Map(agents().map(a => [a.address, a]));
    return this.crews.flatMap(c => {
      const folded = this.folded.has(c.name);
      const seats = [["lead", c.lead, null], ...Object.entries(c.seats ?? {}).map(([s, i]) => [s, i.address, i.task])]
        .filter(([, address]) => address);
      const header = h_flex().id(`twr-crew-${c.name}`).mt(4).h(26).px(8).gap(7).flex_none().items_center()
        .text_size(11.5).text_color(t.accent).rounded(0).hover(s => s.bg(t.hover)).cursor_pointer()
        .tooltip(`${c.cwd} · open desk`)
        .on_click(() => this.openDesk(c.name))
        .child(div().truncate().child(`TWR ${c.name.toUpperCase()}`))
        .child(div().text_color(t.dim).child(String(seats.length)))
        .child(div().flex_1())
        // Clearances waiting on the person: amber, flashing, like a pending clearance strip.
        .when(c.open > 0, el => el.child(h_flex().h(16).px(3).flex_none().items_center().text_size(10)
          .text_color(t.ansi3).border(1).border_color(t.ansi3)
          .loop("opacity", { from: 0.4, to: 1, period: 900 }).child(`CLR ${c.open}`)))
        .child(div().id(`twr-fold-${c.name}`).p(2).flex_none().text_color(t.dim).hover(s => s.text_color(t.foreground))
          .tooltip(folded ? "Show seats" : "Hide seats")
          .on_click((_e, cx) => {
            cx.stop_propagation();
            if (folded) this.folded.delete(c.name); else this.folded.add(c.name);
            cx.notify();
          })
          .child(svg(`mods/workspace-chrome/chevron-${folded ? "right" : "down"}.svg`).size(13)));
      return [header, ...(folded ? [] : seats.flatMap(([seat, address, task]) => [
        this.seatRow(t, c.name, seat, address, task, byAddr, agentBy),
        ...(c.strips ?? []).filter(s => s.seat === seat).map(s => this.stripRow(t, c.name, s)),
      ]))];
    });
  }
}
