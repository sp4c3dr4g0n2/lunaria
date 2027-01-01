// React's JSX functions, with interface text translated on the way in. Views are written in plain English.
import * as R from "react/jsx-runtime";
import { lang, t } from "./index";

const PROPS = ["placeholder", "title", "aria-label", "alt"];
const text = (v: any) => (typeof v === "string" ? t(v) : v);

function translated(type: any, props: any) {
  // Only real elements: components pass their text on to one. Text written by people or models is marked with translate="no".
  if (lang === "en" || (typeof type !== "string" && type !== R.Fragment) || props.translate === "no") return props;
  const p = { ...props };
  for (const k of PROPS) if (typeof p[k] === "string") p[k] = t(p[k]);
  if (type !== "textarea" && type !== "pre") p.children = Array.isArray(p.children) ? p.children.map(text) : text(p.children);
  return p;
}
export const Fragment = R.Fragment;
export const jsx: typeof R.jsx = (type, props, key) => R.jsx(type, translated(type, props), key);
export const jsxs: typeof R.jsxs = (type, props, key) => R.jsxs(type, translated(type, props), key);
export type { JSX } from "react";
