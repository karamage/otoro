const tty = process.stdout.isTTY && !process.env.NO_COLOR;
const wrap = (open: string, close = "\x1b[0m") => (s: string) => (tty ? `${open}${s}${close}` : s);

export const c = {
  bold: wrap("\x1b[1m"),
  dim: wrap("\x1b[2m"),
  red: wrap("\x1b[31m"),
  green: wrap("\x1b[32m"),
  yellow: wrap("\x1b[33m"),
  cyan: wrap("\x1b[36m"),
  otoro: wrap("\x1b[38;5;211m"),
};

const STATUS: Record<string, (s: string) => string> = {
  accepted: c.green,
  candidate: c.cyan,
  rejected: c.dim,
  stale: c.yellow,
  ready: c.green,
  outdated: c.yellow,
  failed: c.red,
  unreachable: c.red,
  analyzing: c.cyan,
  unanalyzed: c.dim,
};

export function statusBadge(status: string): string {
  const label: Record<string, string> = { stale: "要再確認", accepted: "承認", candidate: "候補", rejected: "却下" };
  return (STATUS[status] ?? ((s: string) => s))(`[${label[status] ?? status}]`);
}

export function kindBadge(kind: string): string {
  return c.dim(kind);
}

const visible = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");
const width = (s: string) => [...visible(s)].reduce((w, ch) => w + (/[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe4f\uff00-\uff60\uffe0-\uffe6]/.test(ch) ? 2 : 1), 0);

export function table(headers: string[], rows: string[][]): string {
  const widths = headers.map((h, i) => Math.max(width(h), ...rows.map((r) => width(r[i] ?? ""))));
  const line = (cells: string[]) => cells.map((cell, i) => cell + " ".repeat(Math.max(0, widths[i] - width(cell)))).join("  ").trimEnd();
  return [c.dim(line(headers)), ...rows.map(line)].join("\n");
}
