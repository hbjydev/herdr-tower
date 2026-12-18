// Shared by tower-desk and tower-home (install-desk copies mod/shared/*.js into both:
// Herdr refuses imports and symlinks that leave a mod's folder). Edit here, then
// `mod/sync-shared.sh` to refresh the copies the in-repo checks load.

import { div } from "gpui-kit";
import { exec, terminals } from "herdr";
import * as fs from "fs/promises";

// The ATC display palette (see mods/radar), plus a soft cyan for the person.
export const C = {
  bg: "#141518",
  panel: "#191b1f",
  edge: "#2a2e34",
  map: "#2bb3c0",
  lime: "#cde44c",
  orange: "#f2a43a",
  green: "#62d63a",
  red: "#ff3b30",
  white: "#eef2f4",
  grey: "#7c8288",
  dimGrey: "#4a4f55",
  dimGreen: "#3f8a2a",
};
const CODE = { working: "WRK", blocked: "BLK", done: "DNE", idle: "IDL", error: "ERR" };
const TINT = { working: C.green, blocked: C.red, done: C.lime, idle: C.grey, error: C.red };

export const hhmm = (ts) => {
  const d = new Date(ts);
  return `${String(d.getHours()).padStart(2, "0")}${String(d.getMinutes()).padStart(2, "0")}`;
};
export const statusOf = (address) => terminals().find((t) => t.address === address)?.status ?? null;
export const code = (s) => (s ? CODE[s] ?? "UNK" : "GONE");
export const tint = (s) => (s ? TINT[s] ?? C.grey : C.dimGrey);

export async function readJson(path) {
  try { return JSON.parse(await fs.readFile(path, "utf8")); } catch { return null; }
}

// Runs the tower CLI; never throws. `{ code, stdout, stderr }`.
export async function towerExec(args, opts = {}) {
  return exec("tower", args, { timeout: 90000, ...opts }).catch((e) => ({ code: 1, stdout: "", stderr: String(e) }));
}

export function label(text, color = C.grey) {
  return div().text_size(10.5).font_semibold().text_color(color).child(String(text).toUpperCase());
}

export function button(id, text, color, action) {
  return div().id(id).px(8).py(3).border_1().border_color(color).text_color(color).text_size(11).font_semibold()
    .cursor_pointer().hover((s) => s.bg(C.edge)).on_click(action).child(String(text).toUpperCase());
}
