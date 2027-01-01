import { useCallback, useEffect, useRef, useState } from "react";

export type Row = Record<string, any>;
type Handler = (data: any, kind: string) => void;

const native = "__TAURI_INTERNALS__" in window;

// Inside Telegram the page gets a signed proof of who opened it, which the server checks on every request.
const proof = new URLSearchParams(location.hash.slice(1)).get("tgWebAppData") ?? sessionStorage.getItem("proof") ?? "";
if (proof) sessionStorage.setItem("proof", proof);
/** True on the phone, where credentials, the microphone and safety settings cannot be changed. */
export const remote = !!proof && !native;
function telegram(type: string, data: Row = {}) {
  const w = window as any;
  if (w.TelegramWebviewProxy) w.TelegramWebviewProxy.postEvent(type, JSON.stringify(data));
  else if (window.parent !== window) window.parent.postMessage(JSON.stringify({ eventType: type, eventData: data }), "https://web.telegram.org");
}

export async function call<T = any>(cmd: string, args: Row = {}): Promise<T> {
  if (native) {
    const { invoke } = await import("@tauri-apps/api/core");
    try {
      return await invoke<T>("call", { cmd, args });
    } catch (e) {
      throw new Error(String(e));
    }
  }
  if (remote && cmd === "file_open" && /^https?:/.test(args.path)) return telegram("web_app_open_link", { url: args.path }) as T;
  const r = await fetch("/api/call", { method: "POST", headers: { "content-type": "application/json", ...(remote && { "x-telegram-init-data": proof }) }, body: JSON.stringify({ cmd, args }) });
  const v = await r.json().catch(() => "The core is not running");
  if (!r.ok) throw new Error(String(v));
  return v;
}

const handlers = new Set<[string, Handler]>();
const deliver = (e: { kind: string; data: any }) => handlers.forEach(([k, f]) => (k === "*" || k === e.kind) && f(e.data, e.kind));

export async function connect() {
  if (native) {
    const { listen } = await import("@tauri-apps/api/event");
    await listen<{ kind: string; data: any }>("core", (e) => deliver(e.payload));
  } else if (remote) {
    telegram("web_app_ready");
    telegram("web_app_expand");
    void poll();
  } else {
    const es = new EventSource("/api/events");
    es.onmessage = (e) => deliver(JSON.parse(e.data));
    es.onopen = () => deliver({ kind: "lagged", data: null });
  }
}

async function poll() {
  for (let after = ""; ; ) {
    try {
      const r = await fetch(`/api/poll${after && `?after=${after}`}`, { headers: { "x-telegram-init-data": proof } });
      const v = await r.json();
      if (!r.ok) throw new Error(v);
      after = String(v.last);
      v.events.forEach(deliver);
    } catch {
      await new Promise((ok) => setTimeout(ok, 3000));
    }
  }
}

export function on(kind: string, f: Handler) {
  const h: [string, Handler] = [kind, f];
  handlers.add(h);
  return () => void handlers.delete(h);
}

export function useEvent(kind: string, f: Handler) {
  const ref = useRef(f);
  ref.current = f;
  useEffect(() => on(kind, (d, k) => ref.current(d, k)), [kind]);
}

/** Loads a command's result and reloads it when one of `deps` (a table or an event kind) changes. */
export function useData<T = any>(cmd: string | null, args: Row = {}, deps: string[] = []) {
  const [data, setData] = useState<T>();
  const [error, setError] = useState("");
  const key = JSON.stringify(args);
  const turn = useRef(0);
  const load = useCallback(async () => {
    if (!cmd) return setData(undefined);
    const mine = ++turn.current;
    try {
      const v = await call<T>(cmd, JSON.parse(key));
      // A slower, older answer must not replace a newer one.
      if (mine === turn.current) {
        setData(v);
        setError("");
      }
    } catch (e) {
      if (mine === turn.current) setError((e as Error).message);
    }
  }, [cmd, key]);
  useEffect(() => void load(), [load]);
  const timer = useRef<number>(0);
  useEvent("*", (d, kind) => {
    if (kind === "lagged" || deps.includes(kind) || (kind === "changed" && deps.includes(d))) {
      clearTimeout(timer.current);
      timer.current = window.setTimeout(load, 120);
    }
  });
  return { data, error, reload: load };
}
