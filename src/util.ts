import type { Row } from "./api";
import { lang, t } from "./t";

const f = (o: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(lang === "it" ? "it" : undefined, o);
const time = f({ hour: "2-digit", minute: "2-digit" });
const day = f({ weekday: "short", day: "numeric", month: "short" });
const full = f({ day: "numeric", month: "short", year: "numeric" });

export const sameDay = (a: Date, b: Date) => a.toDateString() === b.toDateString();

/** Seconds since 1970 as "14:05", "Tomorrow 14:05", "Mon 5 Jan 14:05" or "5 Jan 2024". */
export function when(ts: number | null | undefined, now = new Date()): string {
  if (!ts) return "";
  const d = new Date(ts * 1000);
  const shift = (n: number) => new Date(now.getFullYear(), now.getMonth(), now.getDate() + n);
  if (sameDay(d, now)) return time.format(d);
  if (sameDay(d, shift(1))) return `${t("Tomorrow")} ${time.format(d)}`;
  if (sameDay(d, shift(-1))) return `${t("Yesterday")} ${time.format(d)}`;
  return d.getFullYear() === now.getFullYear() || Math.abs(+d - +now) < 180 * 864e5 ? `${day.format(d)} ${time.format(d)}` : full.format(d);
}
export const clock = (ms: number) => f({ hour: "2-digit", minute: "2-digit", second: "2-digit" }).format(ms);

/** Local "2026-03-01T15:00", the form date inputs and the core use. */
export function local(d: Date): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;
}
export const fromTs = (ts?: number | null) => (ts ? local(new Date(ts * 1000)) : "");

export function size(n: number): string {
  const u = ["B", "KB", "MB", "GB", "TB"];
  const i = n ? Math.min(Math.floor(Math.log10(n) / 3), 4) : 0;
  return `${(n / 1000 ** i).toFixed(i && n / 1000 ** i < 10 ? 1 : 0)} ${u[i]}`;
}
export const number = (n: any) => (typeof n === "number" ? new Intl.NumberFormat(lang === "it" ? "it" : undefined, { maximumFractionDigits: 2, notation: Math.abs(n) >= 1e6 ? "compact" : "standard" }).format(n) : "");

export function parse<T>(s: any, fallback: T): T {
  if (typeof s !== "string") return s ?? fallback;
  try {
    return JSON.parse(s) ?? fallback;
  } catch {
    return fallback;
  }
}

export type Item = { kind: "user" | "assistant" | "steps"; id: number; run?: string; text: string; images: string[]; steps: Row[]; created: number };

/** Turns stored messages into what is shown: tool calls and their results fold into one block per stretch of work. */
export function timeline(rows: Row[]): Item[] {
  const out: Item[] = [];
  const steps = new Map<string, Row>();
  for (const m of rows) {
    const base = { id: m.id, run: m.run_id ?? undefined, images: parse<string[]>(m.images, []), steps: [] as Row[], created: m.created };
    if (m.role === "tool") {
      const s = steps.get(m.tool_call_id);
      if (s) Object.assign(s, { output: m.content, status: m.content.startsWith("Error:") ? "error" : "ok" });
      continue;
    }
    // Screenshots are stored as user messages because models need them there; the user did not write them.
    if (m.role === "user" && m.content.startsWith("<untrusted-content")) continue;
    const text = m.role === "user" ? m.content.split("\n\n<untrusted-content")[0] : m.content;
    if (text.trim() || base.images.length) out.push({ kind: m.role, text, ...base });
    const calls = parse<Row[]>(m.tool_calls, []).filter((c) => c.name !== "plan_set");
    if (calls.length) {
      let block = out.at(-1);
      if (block?.kind !== "steps") out.push((block = { kind: "steps", text: "", ...base, images: [], steps: [] }));
      for (const c of calls) {
        const s = { name: c.name, args: c.args, status: "running" };
        steps.set(c.id, s);
        block.steps.push(s);
      }
    }
  }
  return out;
}

const LABELS: Record<string, string> = {
  find_tools: "Looked for tools", file_read: "Read a file", file_write: "Wrote a file", file_edit: "Edited a file", file_list: "Looked in a folder", web_search: "Searched the web", web_fetch: "Read a web page",
  shell: "Ran a command", task_save: "Saved a task", event_save: "Saved an event", memory_save: "Remembered something", memory_search: "Searched memory", comms_search: "Searched messages", comms_read: "Read a message",
  comms_send: "Sent a message", comms_draft: "Drafted a message", business_save: "Updated a business", fact_add: "Recorded a finding", dashboard_save: "Updated a dashboard", skill_read: "Read a skill", background_task: "Started a background task",
};
export const label = (tool: string) => LABELS[tool] ?? tool.replace(/^mcp__/, "").replace(/_+/g, " ").replace(/^./, (c) => c.toUpperCase());

/** The most telling argument of a call, for one-line summaries. */
export function gist(args: any): string {
  if (!args || typeof args !== "object") return "";
  const v = ["query", "url", "path", "command", "title", "name", "to", "action", "content", "address", "target"].map((k) => args[k]).find((x) => typeof x === "string" && x) ?? "";
  return v.length > 110 ? v.slice(0, 110) + "…" : v;
}

/** Monday-first weeks covering a month. */
export function weeks(month: Date): Date[][] {
  const first = new Date(month.getFullYear(), month.getMonth(), 1);
  const lead = (first.getDay() + 6) % 7;
  const rows = Math.ceil((lead + new Date(month.getFullYear(), month.getMonth() + 1, 0).getDate()) / 7);
  return Array.from({ length: rows }, (_, w) => Array.from({ length: 7 }, (_, d) => new Date(first.getFullYear(), first.getMonth(), 1 - lead + w * 7 + d)));
}
