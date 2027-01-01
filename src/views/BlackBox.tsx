import { ChevronRight, Download, Eraser, Mic, MicOff, Scissors, Search, Trash2 } from "lucide-react";
import { useState } from "react";
import { call, type Row, useData, useEvent } from "../api";
import { DeleteButton, Empty, Line, Page, remove, Segmented, Toggle, useAction, useApp } from "../ui";
import { clock, parse, when } from "../util";

const MODELS: Record<string, string> = { tiny: "Fast (116 MB)", base: "Balanced (208 MB)", small: "Accurate (639 MB)" };

export default function BlackBox() {
  const { state, set, toast } = useApp();
  const b = state.blackbox, cfg = state.settings.blackbox;
  const [seconds, setSeconds] = useState(30);
  const [custom, setCustom] = useState(120);
  const [query, setQuery] = useState("");
  const [pct, setPct] = useState<number>();
  const { data: clips } = useData<Row[]>("clips", { query }, ["clips"]);
  const { data: mics } = useData<Row[]>("microphones");
  const [run, busy] = useAction();
  const [making, isMaking] = useAction();
  useEvent("download", (d) => setPct(d.done ? undefined : d.percent));
  const put = (v: Row) => run(() => set("blackbox", { ...cfg, ...v }));
  const total = cfg.segments * cfg.segment_seconds;
  // Audio settings are fixed while the microphone is open.
  const locked = b.microphone_open;
  const minutes = (s: number) => (s < 60 ? `${s} s` : `${+(s / 60).toFixed(1)} min`);

  return (
    <Page title="Black Box" about="Remembers the last few minutes of sound, only in memory and only while you leave it on.">
      <section className={`recorder card${b.recording ? " on" : ""}`}>
        <div className="row spread">
          <div>
            <h2>{b.recording ? "Recording to memory" : "Off"}</h2>
            <p className="muted">{b.recording ? `${minutes(Math.round(b.seconds))} of ${minutes(total)} held. Older sound is discarded.` : "The microphone is closed and nothing is held."}</p>
          </div>
          <div className="row">
            <button disabled={!b.seconds} onClick={() => run(() => call("blackbox_clear"), "The buffer is empty.")}><Eraser size={16} /> Clear now</button>
            <button className={b.recording ? "danger" : "primary"} disabled={busy} onClick={() => run(() => call(b.recording ? "blackbox_stop" : "blackbox_start"))}>{b.recording ? <><MicOff size={16} /> Turn off</> : <><Mic size={16} /> Turn on</>}</button>
          </div>
        </div>
        <div className="segments" role="img" aria-label={`${b.segments.length} of ${cfg.segments} segments in memory`}>
          {Array.from({ length: cfg.segments }, (_, i) => <div key={i} title={b.segments[i] && `From ${clock(b.segments[i].start)}`}><i style={{ width: `${Math.min(100, ((b.segments[i]?.seconds ?? 0) / cfg.segment_seconds) * 100)}%` }} /></div>)}
        </div>
        {b.microphone_open && <div className="level" role="meter" aria-label="Microphone level" aria-valuenow={Math.round(b.level * 100)} aria-valuemin={0} aria-valuemax={100}><i style={{ width: `${Math.min(100, Math.sqrt(b.level) * 160)}%` }} /></div>}
      </section>

      <section>
        <h2>Quick clip</h2>
        <div className="row wrap">
          <Segmented label="Length" value={seconds} onChange={setSeconds} options={[[30, "30 seconds"], [60, "1 minute"], [300, "5 minutes"], [-1, "Custom"]]} />
          {seconds === -1 && <input type="number" min={5} max={3600} value={custom} aria-label="Seconds" className="short" onChange={(e) => setCustom(+e.target.value)} />}
          <button className="primary" disabled={isMaking || !b.seconds || !b.model_ready} onClick={() => making(() => call("clip", { seconds: seconds === -1 ? custom : seconds }), "Clip saved.")}><Scissors size={16} /> {isMaking ? "Transcribing" : "Clip and analyse"}</button>
        </div>
        <p className="muted">Saves the text with a summary, decisions and tasks. The sound itself is not saved.</p>
        {!b.model_ready && (
          <div className="banner"><Download size={17} /><span className="grow">{pct === undefined ? `Transcription and the wake phrase need the speech model: ${MODELS[cfg.model]}. It runs on this computer.` : `Downloading, ${pct}%`}</span>
            <button disabled={busy} onClick={() => run(() => call("speech_download", { size: cfg.model }), "The speech model is ready.").then(() => setPct(undefined))}>Download</button></div>
        )}
      </section>

      {b.lines.length > 0 && <section><h2>Heard just now</h2><ul className="plain log">{b.lines.map((l: Row, i: number) => <li key={i}><time>{clock(l.ts)}</time>{l.text}</li>)}</ul></section>}

      <section>
        <h2>Clips</h2>
        {(!!clips?.length || query) && <div className="search"><Search size={17} /><input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search transcripts and summaries" aria-label="Search clips" /></div>}
        {clips && !clips.length && <Empty title={query ? "Nothing found" : "No clips yet"} />}
        {clips?.map((c) => <Clip key={c.id} c={c} />)}
      </section>

      <section>
        <h2>Settings</h2>
        {locked && <p className="muted">Turn the microphone off to change the sound settings.</p>}
        <div className="card">
          <Line title="Microphone"><select aria-label="Microphone" disabled={locked} value={cfg.device} onChange={(e) => put({ device: e.target.value })}><option value="">System default</option>{mics?.map((m) => <option key={m.id} value={m.id}>{m.name}</option>)}</select></Line>
          <Line title="Memory" about={`Keeps ${minutes(total)}, about ${Math.ceil((total * cfg.rate * 2) / 1e6)} MB. One hour at most.`}>
            <select aria-label="Number of segments" disabled={locked} value={cfg.segments} onChange={(e) => put({ segments: +e.target.value })}>{withValue([1, 2, 3, 5, 10, 15, 30], cfg.segments).map((n) => <option key={n} value={n}>{n} segments</option>)}</select>
            <select aria-label="Segment length" disabled={locked} value={cfg.segment_seconds} onChange={(e) => put({ segment_seconds: +e.target.value })}>{withValue([15, 30, 60, 120, 300], cfg.segment_seconds).map((n) => <option key={n} value={n}>of {minutes(n)}</option>)}</select>
          </Line>
          <Line title="Quality"><select aria-label="Quality" disabled={locked} value={cfg.rate} onChange={(e) => put({ rate: +e.target.value })}><option value={8000}>Telephone, 8 kHz</option><option value={16000}>Speech, 16 kHz</option><option value={48000}>High, 48 kHz</option></select></Line>
          <Line title="Wake phrase" about="Heard on this computer while Black Box is on. It then starts a live conversation, or sends the rest of your sentence to Velatura."><Toggle label="Wake phrase" on={cfg.wake_enabled} onChange={(v) => put({ wake_enabled: v })} /></Line>
          {cfg.wake_enabled && <>
            <Line title="Phrase"><Blur value={cfg.wake_phrase} label="Wake phrase text" onSave={(v) => v.trim().split(/\s+/).length < 2 ? toast("Use at least two words, so it is not triggered by accident.", true) : put({ wake_phrase: v.trim() })} /></Line>
            <Line title="Sound sent with it" about="Seconds from before the wake phrase that are sent to Google Gemini when the live conversation starts."><Blur type="number" value={String(cfg.preroll_seconds)} label="Seconds before the wake phrase" onSave={(v) => put({ preroll_seconds: Math.min(300, Math.max(0, +v || 0)) })} /></Line>
          </>}
          <Line title="Live transcript" about="Shows recent speech as text. It is discarded with the sound."><Toggle label="Live transcript" on={cfg.transcribe} onChange={(v) => put({ transcribe: v })} /></Line>
          <Line title="Speech model"><select aria-label="Speech model" value={cfg.model} onChange={(e) => put({ model: e.target.value })}>{Object.entries(MODELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}</select></Line>
          <Line title="Spoken language" about="Two-letter code such as it or en. Leave empty to detect it."><Blur value={cfg.language} label="Language code" onSave={(v) => put({ language: v.trim().toLowerCase().slice(0, 3) })} /></Line>
          <Line title="Speech threshold" about="Raise it in a noisy room, lower it if quiet speech is missed."><input type="range" min={0.003} max={0.08} step={0.001} disabled={locked} aria-label="Speech threshold" value={cfg.vad_threshold} onChange={(e) => put({ vad_threshold: +e.target.value })} /></Line>
        </div>
        <p className="muted">Other people may be heard too. In many places you must tell them, or get their consent.</p>
      </section>
    </Page>
  );
}

const withValue = (list: number[], v: number) => (list.includes(v) ? list : [...list, v].sort((a, b) => a - b));

/** Saves when the field loses focus, not on every key. */
export function Blur({ value, onSave, label, type = "text", placeholder }: { value: string; onSave: (v: string) => void; label: string; type?: string; placeholder?: string }) {
  return <input key={value} type={type} defaultValue={value} aria-label={label} placeholder={placeholder} onBlur={(e) => e.target.value !== value && onSave(e.target.value)} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />;
}

function Clip({ c }: { c: Row }) {
  const { toast } = useApp();
  const [run] = useAction();
  const a = parse<Row>(c.analysis, {});
  const [added, setAdded] = useState<number[]>([]);
  return (
    <article className="card clip">
      <header className="row spread"><h3>{when(c.created)}, {c.seconds} s</h3><DeleteButton what="clip" onDelete={() => remove("clips", c.id)}><Trash2 size={16} /></DeleteButton></header>
      {a.summary && <p>{a.summary}</p>}
      {!c.analysis && <p className="muted">Analysing.</p>}
      {a.error && <p className="error">No analysis: {a.error}</p>}
      {a.decisions?.length > 0 && <><b>Decisions</b><ul>{a.decisions.map((d: string, i: number) => <li key={i}>{d}</li>)}</ul></>}
      {a.tasks?.length > 0 && <><b>Tasks heard</b><ul className="plain">{a.tasks.map((t: Row, i: number) => <li key={i} className="row"><span className="grow">{t.title} {t.due && <span className="muted">by {t.due}</span>}</span><button disabled={added.includes(i)} onClick={() => run(() => call<string>("task_save", { title: t.title, due: t.due ?? undefined })).then((r) => r && (setAdded([...added, i]), toast("Task added.")))}>{added.includes(i) ? "Added" : "Add task"}</button></li>)}</ul></>}
      {a.questions?.length > 0 && <><b>Open questions</b><ul>{a.questions.map((d: string, i: number) => <li key={i}>{d}</li>)}</ul></>}
      <details className="steps"><summary><ChevronRight size={15} />Transcript</summary><p className="transcript">{c.transcript}</p></details>
    </article>
  );
}
