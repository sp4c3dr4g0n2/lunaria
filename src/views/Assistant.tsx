import { ArrowUp, Check, ChevronRight, Circle, CircleAlert, ImagePlus, LoaderCircle, Mic, Square, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { call, remote, type Row, useData, useEvent } from "../api";
import { Text, useAction, useApp } from "../ui";
import { gist, type Item, label, parse, timeline, when } from "../util";

const STARTERS = ["What needs my attention today?", "Find a business I could start with 1,000 euros", "Read my latest messages and draft the replies", "Turn the files in my workspace into a summary"];

export default function Assistant() {
  const { state, toast, go } = useApp();
  const { data, error } = useData<Row[]>("messages", {}, ["messages"]);
  const [older, setOlder] = useState<Row[]>([]);
  const [draft, setDraft] = useState("");
  const [images, setImages] = useState<string[]>([]);
  const [stream, setStream] = useState("");
  const [plan, setPlan] = useState<Row[]>([]);
  const [live, setLive] = useState<Row>({});
  const [failed, setFailed] = useState<Row>();
  const [run] = useAction();
  const active = state.running.find((r: Row) => r.conv === "main");
  const box = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  useEvent("delta", (d) => d.conv === "main" && setStream((s) => s + d.text));
  useEvent("delta_reset", (d) => d.conv === "main" && setStream(""));
  useEvent("plan", (d) => d.conv === "main" && setPlan(d.steps));
  useEvent("live", (d) => setLive((p) => (d.state === "ended" ? {} : { ...p, ...d })));
  useEvent("run", (d) => {
    if (d.conv !== "main") return;
    if (d.status === "running") { setPlan([]); setFailed(undefined); }
    if (d.status === "failed") setFailed(d);
    setStream("");
  });
  // The stored message replaces the streamed text.
  useEffect(() => setStream(""), [data]);
  useEffect(() => { if (active) setPlan((p) => (p.length ? p : parse(active.plan, []))); }, [active]);
  useLayoutEffect(() => { if (stick.current && box.current) box.current.scrollTop = box.current.scrollHeight; }, [data, stream, active, plan, failed]);

  const rows = [...older.filter((o) => !data?.some((d) => d.id === o.id)), ...(data ?? [])];
  const items = timeline(rows);
  const send = () => {
    if (!draft.trim() && !images.length) return;
    const text = draft;
    stick.current = true;
    setDraft("");
    call("send", { text, images }).then(() => setImages([])).catch((e) => { setDraft(text); toast(e.message, true); });
  };
  const attach = (files: Iterable<File>) => {
    for (const f of files) {
      if (!f.type.startsWith("image/")) { toast("Only images can be attached here. Add documents on the Files page."); continue; }
      const r = new FileReader();
      r.onload = () => setImages((i) => [...i, r.result as string].slice(0, 6));
      r.readAsDataURL(f);
    }
  };
  const talk = () => {
    if (state.live) return run(() => call("live_stop"));
    if (!state.live_available) { toast("Live conversation needs a Google Gemini key."); return go("settings", "voice"); }
    run(() => call("live_start"), remote ? "Talking happens at the computer, with its microphone and speakers." : undefined);
  };
  const loadOlder = async () => {
    const more = await run(() => call<Row[]>("messages", { before: rows[0]?.id }));
    if (more) { stick.current = false; setOlder([...more, ...older]); if (!more.length) toast("This is the beginning."); }
  };

  return (
    <div className="assistant">
      <div className="thread" ref={box} onScroll={(e) => { const b = e.currentTarget; stick.current = b.scrollHeight - b.scrollTop - b.clientHeight < 80; }}>
        <div className="column">
          {error && <p className="error">{error}</p>}
          {data && rows.length >= 80 && <button className="quiet center" onClick={loadOlder}>Show earlier messages</button>}
          {data && !items.length && (
            <div className="hello">
              <h1>{greeting()}{state.settings.user_name && `, ${state.settings.user_name}`}.</h1>
              <p className="muted">Tell me what you want done. I plan it, do it with your tools, and ask before anything that cannot be undone or reaches other people.</p>
              <div className="starters">{STARTERS.map((s) => <button key={s} onClick={() => call("send", { text: s }).catch((e) => toast(e.message, true))}>{s}</button>)}</div>
            </div>
          )}
          {items.map((m) => m.kind === "steps" ? <Steps key={`s${m.id}`} item={m} live={!!active && active.id === m.run} /> : (
            <article key={m.id} className={`msg ${m.kind}`} aria-label={m.kind === "user" ? "You" : "Lunaria"}>
              {m.images.map((i, n) => <img key={n} src={i} alt="Attached image" />)}
              {m.kind === "user" ? <p translate="no">{m.text}</p> : <Text>{m.text}</Text>}
              <time>{when(m.created)}</time>
            </article>
          ))}
          {stream && <article className="msg assistant" aria-live="off"><Text>{stream}</Text></article>}
          {active && plan.length > 0 && (
            <ol className="plan" aria-label="Plan">
              {plan.map((s, i) => <li key={i} className={s.status}>{s.status === "done" ? <Check size={15} /> : s.status === "doing" ? <LoaderCircle size={15} className="spin" /> : s.status === "failed" ? <X size={15} /> : <Circle size={15} />}{s.title}</li>)}
            </ol>
          )}
          {active && !stream && <Working since={active.started} waiting={state.approvals.some((a: Row) => a.run === active.id)} />}
          {failed && !active && (
            <div className="failed" role="alert">
              <CircleAlert size={18} /><span>{failed.error}</span>
              <button onClick={() => { setFailed(undefined); run(() => call("run_resume", { id: failed.id })); }}>Continue</button>
            </div>
          )}
        </div>
      </div>

      <div className="composer-wrap">
        {live.state && (
          <div className="live glass" role="status">
            <i className={`presence ${live.state}`} />
            <span><b>{{ connecting: "Connecting", listening: "Listening", speaking: "Speaking", working: "Working on it" }[live.state as string]}</b>{live.text && ` ${live.text}`}</span>
            <button onClick={talk}>End</button>
          </div>
        )}
        <div className="composer glass" onDragOver={(e) => e.preventDefault()} onDrop={(e) => (e.preventDefault(), attach(e.dataTransfer.files))}>
          {images.length > 0 && <div className="thumbs">{images.map((i, n) => <button key={n} aria-label="Remove image" onClick={() => setImages(images.filter((_, x) => x !== n))}><img src={i} alt="" /><X size={14} /></button>)}</div>}
          <textarea rows={1} value={draft} autoFocus placeholder={active ? "Add a message; it is handled next" : "Ask or delegate anything"} aria-label="Message"
            onChange={(e) => setDraft(e.target.value)}
            onPaste={(e) => e.clipboardData.files.length && (e.preventDefault(), attach(e.clipboardData.files))}
            onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); send(); } }} />
          <div className="row">
            <label className="icon" title="Attach images"><ImagePlus size={19} /><input type="file" accept="image/*" multiple hidden aria-label="Attach images" onChange={(e) => (attach(e.target.files ?? []), (e.target.value = ""))} /></label>
            <span className="model muted" title="Model in use">{active?.model ?? ""}</span>
            <button className={state.live ? "icon on" : "icon"} aria-label={state.live ? "End live conversation" : "Start live conversation"} title="Live conversation" onClick={talk}><Mic size={19} /></button>
            {active && !draft.trim()
              ? <button className="send stop" aria-label="Stop" title="Stop" onClick={() => run(() => call("stop", { id: active.id }))}><Square size={15} fill="currentColor" /></button>
              : <button className="send" aria-label="Send" title="Send" disabled={!draft.trim() && !images.length} onClick={send}><ArrowUp size={20} /></button>}
          </div>
        </div>
      </div>
    </div>
  );
}

const greeting = () => { const h = new Date().getHours(); return h < 5 ? "Good night" : h < 12 ? "Good morning" : h < 18 ? "Good afternoon" : "Good evening"; };

export function Working({ since, waiting }: { since: number; waiting: boolean }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const t = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(t); }, []);
  const s = Math.max(0, Math.floor(now / 1000 - since));
  return <p className="working muted" role="status"><i className="presence working" />{waiting ? "Waiting for your approval" : "Working"} <span aria-hidden>{s >= 60 ? `${Math.floor(s / 60)} min ${s % 60} s` : `${s} s`}</span></p>;
}

export function Steps({ item, live }: { item: Item; live: boolean }) {
  const last = item.steps.at(-1)!;
  const bad = item.steps.filter((s) => s.status === "error").length;
  return (
    <details className="steps">
      <summary>
        <ChevronRight size={15} />
        {live && last.status === "running" ? <><LoaderCircle size={14} className="spin" /> {label(last.name)} <span className="muted">{gist(last.args)}</span></>
          : <>{item.steps.length === 1 ? <>{label(last.name)} <span className="muted">{gist(last.args)}</span></> : `${item.steps.length} steps`}{bad > 0 && <span className="bad-text">{bad} failed</span>}</>}
      </summary>
      <ul>
        {item.steps.map((s, i) => (
          <li key={i}>
            <details>
              <summary>{s.status === "error" ? <X size={14} className="bad-text" /> : s.status === "running" ? <Circle size={14} /> : <Check size={14} />}{label(s.name)} <span className="muted">{gist(s.args)}</span></summary>
              <pre>{JSON.stringify(s.args, null, 2)}</pre>
              {s.output && <pre>{s.output}</pre>}
            </details>
          </li>
        ))}
      </ul>
    </details>
  );
}
