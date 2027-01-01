import { Building2 } from "lucide-react";
import { useEffect, useState } from "react";
import { call, type Row, useData } from "../api";
import { Empty, Field, Page, Segmented, Status, submit, useAction } from "../ui";
import { when } from "../util";

const LIGHTS: [string, string][] = [["working", "#35e07a"], ["slow", "#ffb52e"], ["note", "#f4f7ff"], ["failing", "#ff4b4b"], ["help", "#ff7a2e"], ["paused", "#b9a6ff"], ["done", "#3aa0ff"], ["stopped", "#8a93a0"]];
const KIND: Record<string, ["good" | "warn" | "bad", string]> = { progress: ["good", "Progress"], problem: ["bad", "Problem"], needed: ["warn", "Needs you"] };
const count = (r: Row, ...l: string[]) => r.agents.filter((a: Row) => l.some((x) => a.lights.includes(x))).length;

/** The same black cubes as on the desks: each lights up by itself. */
const Cubes = ({ on }: { on: string[] }) => (
  <span className="cubes" role="img" aria-label={on.join(", ")}>{LIGHTS.map(([k, c]) => <i key={k} style={on.includes(k) ? { background: c } : undefined} />)}</span>
);

export default function Office() {
  const { data, error, reload } = useData<Row>("office", {}, ["office", "office_rooms"]);
  const [open, setOpen] = useState<number>();
  useEffect(() => {
    const t = setInterval(reload, 10000);
    return () => clearInterval(t);
  }, [reload]);
  const used: Row[] = data?.rooms.filter((r: Row) => r.used) ?? [];
  const empty: Row[] = data?.rooms.filter((r: Row) => !r.used) ?? [];
  const room = data?.rooms.find((r: Row) => r.n === (open ?? used[0]?.n));
  return (
    <Page title="The Office" about="Your rooms of agents: what they are doing, the models they use, and the two who run each room.">
      {error && <p className="error">{error}</p>}
      {data && !data.installed && <Empty icon={<Building2 size={28} />} title="The Office is not installed">Install it from Supernova.</Empty>}
      {!!data?.news.length && (
        <section>
          <h2>Reports</h2>
          <ul className="rows">{data.news.slice(-5).reverse().map((x: Row) => (
            <li key={x.ts + x.text} className="item"><span><Status kind={KIND[x.kind][0]}>{KIND[x.kind][1]}</Status> <b>{`Room ${x.room}`}</b> <small className="muted">{when(x.ts)}</small><p>{x.text}</p></span></li>
          ))}</ul>
        </section>
      )}
      <ul className="rows">
        {used.map((r) => (
          <li key={r.n}><button className="item" aria-pressed={room?.n === r.n} onClick={() => setOpen(r.n)}>
            <span><b>{`Room ${r.n}`}</b> {r.name}<small className="muted">{count(r, "working")} <span>at work</span>, {count(r, "help", "failing")} <span>need help</span>, {count(r, "done")} <span>done</span></small></span>
          </button></li>
        ))}
      </ul>
      {!!empty.length && <div className="row office-empty"><small className="muted">Empty rooms</small>{empty.map((r) => <button key={r.n} aria-pressed={room?.n === r.n} onClick={() => setOpen(r.n)}>{r.n}</button>)}</div>}
      {room && <Room key={room.n} r={room} reload={reload} />}
    </Page>
  );
}

function Room({ r, reload }: { r: Row; reload: () => void }) {
  const [who, setWho] = useState<"hr" | "boss">("hr");
  const [text, setText] = useState("");
  const [said, setSaid] = useState<Record<string, string>>({});
  const [run, busy] = useAction();
  const hear = (f: Promise<string>) => f.then((t) => setSaid((s) => ({ ...s, [who]: t })));
  const send = (order: boolean) => text.trim() && run(async () => {
    if (order) await call("office_order", { room: r.n, who, text });
    else await hear(call("office_ask", { room: r.n, who, text }));
    setText("");
  }, order ? "Order sent. The team changes in a few minutes." : undefined);
  return (
    <section className="card">
      <h2>{`Room ${r.n}`}</h2>
      <div className="row office-empty">
        <Segmented label="Talk to" value={who} onChange={setWho} options={[["hr", "HR"], ["boss", "The boss"]]} />
        <button disabled={busy} onClick={() => run(() => hear(call("office_brief", { room: r.n, who })))}>Briefing</button>
        <button disabled={busy} onClick={() => run(() => call("office_call", { room: r.n, who }), "The phone rings in a moment.")}>Call me</button>
      </div>
      {(busy || said[who] || r[who]) && <p className="office-said" aria-live="polite">{busy ? "Thinking..." : said[who] || r[who]}</p>}
      <Field label="Message" hint="Talk reaches only this person. Order makes both decide and changes the team."><textarea rows={3} value={text} onChange={(e) => setText(e.target.value)} /></Field>
      <div className="row"><button className="primary" disabled={busy || !text.trim()} onClick={() => send(false)}>Talk</button><button disabled={busy || !text.trim()} onClick={() => send(true)}>Order</button></div>
      <h2>Models</h2>
      {!r.own_keys ? <p className="muted">This room uses Lunaria's keys, in Settings.</p> : (
        <div className="grid2">{[["gemini", "Gemini key"], ["nvidia", "NVIDIA key"]].map(([service, name]) => (
          <form key={service} onSubmit={submit((v) => { if (v.value) run(() => call("office_key", { room: r.n, service, value: v.value }), "Key saved.").then(reload); })}>
            <Field label={name} hint={r.keys[service] ? "Saved. Write a new one to replace it." : "Not set"}><input name="value" type="password" autoComplete="off" /></Field>
            <div className="row"><button disabled={busy}>Save</button>{r.keys[service] && <button type="button" disabled={busy} onClick={() => run(() => call("office_key", { room: r.n, service, value: "" }), "Key removed.").then(reload)}>Remove</button>}</div>
          </form>
        ))}</div>
      )}
      {!!r.agents.length && <><h2>Agents and their lights</h2>
        <ul className="office-agents">{r.agents.map((a: Row) => <li key={a.id} title={a.task}><Cubes on={a.lights} /><span>{a.id.replace(/_/g, " ")}</span></li>)}</ul></>}
    </section>
  );
}
