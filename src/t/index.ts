import it from "./it";

/** The language of the interface. It is fixed at start; a change reloads the page. */
export const lang: "it" | "en" = typeof window === "undefined" ? "en" : ((localStorage.lang || navigator.language).startsWith("it") ? "it" : "en");

/** Keeps the page in the language chosen in Settings. Returns true when the page is about to reload. */
export function follow(setting: string): boolean {
  const want = /^it/i.test(setting) ? "it" : setting ? "en" : "";
  if ((localStorage.lang ?? "") === want) return false;
  const now = lang;
  localStorage.lang = want;
  if ((want || navigator.language).startsWith("it") === (now === "it")) return false;
  location.reload();
  return true;
}

// Keys with {} match any text in that place, which is then translated by itself.
const patterns = Object.entries(it).filter(([k]) => k.includes("{}"))
  // The most specific one wins: "Delete {}?" before "Delete {}".
  .sort(([a], [b]) => b.length - a.length).map(([k, v]) => [new RegExp(`^${k.split("{}").map((p) => p.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("(.+?)")}$`, "s"), v] as const);
const known = new Map<string, string>();

export function translate(s: string): string {
  const core = s.trim();
  if (!core || core.length > 400) return s;
  let out = known.get(core);
  if (out === undefined) {
    out = (it as Record<string, string>)[core];
    if (out === undefined) for (const [re, v] of patterns) {
      const m = re.exec(core);
      if (m) { let i = 0; out = v.replace(/\{\}/g, () => translate(m[++i])); break; }
    }
    out ??= core;
    if (known.size > 5000) known.clear();
    known.set(core, out);
  }
  return out === core ? s : s.replace(core, () => out);
}
export const t = (s: string) => (lang === "it" ? translate(s) : s);
