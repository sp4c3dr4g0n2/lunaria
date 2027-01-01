import fs from "node:fs";
import { parseAst } from "vite";
import { expect, test } from "vitest";
import { translate } from "./index";
import it from "./it";

const SHOWN = new Set(["title", "label", "about", "hint", "placeholder", "aria-label", "alt", "what"]);
// Arguments of these never reach the screen.
const SILENT = new Set(["call", "useData", "useEvent", "set", "go", "on", "startsWith", "endsWith", "includes", "split", "join", "replace", "getItem", "setItem", "matchMedia", "f", "emit", "telegram", "querySelector", "test"]);

/** Every text in the views that a person can read. */
export function texts(): string[] {
  const out = new Set<string>();
  const add = (s: string) => { s = s.trim(); if (/[A-Za-z]{2}/.test(s)) out.add(s); };
  const wordy = (s: string) => /^[A-Z][a-z]/.test(s) || /[A-Za-z0-9}] [A-Za-z(]/.test(s);
  const walk = (n: any, shown: boolean): void => {
    if (!n || typeof n !== "object") return;
    if (Array.isArray(n)) return n.forEach((x) => walk(x, shown));
    switch (n.type) {
      case "ImportDeclaration": case "TSTypeAliasDeclaration": case "TSTypeAnnotation": case "TSAsExpression": if (n.type !== "TSAsExpression") return; return walk(n.expression, shown);
      case "JSXText": { const s = n.value.split("\n").map((l: string, i: number, a: string[]) => (i ? l.trimStart() : l).slice(0) && (i < a.length - 1 ? (i ? l.trimStart() : l).trimEnd() : i ? l.trimStart() : l)).filter(Boolean).join(" "); return add(s); }
      case "JSXAttribute": { const k = typeof n.name.name === "string" ? n.name.name : ""; if (SHOWN.has(k)) { if (n.value?.type === "Literal") add(n.value.value); else walk(n.value, true); } else if (n.value?.type === "JSXExpressionContainer" && !["className", "type", "name", "value", "role", "key", "style", "kind", "defaultValue", "translate"].includes(k)) walk(n.value, false); return; }
      case "CallExpression": { const c = n.callee.name ?? n.callee.property?.name; walk(n.callee.object, false); return n.arguments.forEach((a: any) => (SILENT.has(c) && a.type !== "ArrowFunctionExpression" ? undefined : walk(a, false))); }
      case "BinaryExpression": if (["===", "!==", "==", "in"].includes(n.operator)) return; break;
      case "MemberExpression": return walk(n.object, false);
      case "Property": return walk(n.value, false);
      case "Literal": if (typeof n.value === "string" && (shown || wordy(n.value))) add(n.value); return;
      case "TemplateLiteral": { const s = n.quasis.map((q: any) => q.value.cooked).join("{}"); if (shown || wordy(s)) add(s); return walk(n.expressions, false); }
    }
    for (const k in n) if (k !== "type" && k !== "typeAnnotation" && k !== "typeArguments") walk(n[k], shown);
  };
  for (const d of ["src/", "src/views/"]) for (const f of fs.readdirSync(d)) if (/\.tsx?$/.test(f) && !/test|main/.test(f)) walk(parseAst(fs.readFileSync(d + f, "utf8"), { lang: f.endsWith("x") ? "tsx" : "ts" } as any), false);
  return [...out];
}

test("every interface text has an Italian translation", () => {
  const missing = texts().filter((s) => !(s in it));
  if (process.env.LIST) fs.writeFileSync(process.env.LIST, missing.join("\n"));
  expect(missing).toEqual([]);
});

test("patterns translate what they capture", () => {
  expect(translate(" Delete task? ")).toBe(" Eliminare attività? ");
  expect(translate("3 steps")).toBe("3 passi");
  expect(translate("Nome di una persona")).toBe("Nome di una persona");
});
