import { ArrowLeft, ArrowUp, BriefcaseBusiness, Check, ChevronRight, Circle, Dices, Folder, LoaderCircle, Trash2 } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { call, type Row, useData, useEvent } from "../api";
import { DeleteButton, Empty, Field, Modal, Line, Page, remove, Status, submit, Text, Toggle, useAction, useApp } from "../ui";
import { label, number, timeline, when } from "../util";
import { lang } from "../t";
import { Steps, Working } from "./Assistant";

const euro = (cents: number) => (cents / 100).toLocaleString(lang === "it" ? "it" : undefined, { style: "currency", currency: "EUR" });
const STATUS = ["idea", "validating", "building", "active", "paused", "closed"];
/** Runs that work on this business: its own conversation, and the steps Lunaria takes. */
const jobs = (running: Row[], id: number) => running.filter((r) => r.conv === `business-${id}` || r.conv.startsWith(`run:business-${id}-`));
const cap = (s: string) => s.replace(/^./, (c) => c.toUpperCase());

export default function Business() {
  const { arg, go, state } = useApp();
  const [id, setId] = useState<number | undefined>(arg);
  const { data, error } = useData<Row[]>("businesses", {}, ["businesses", "tasks"]);
  const [idea, setIdea] = useState(false);
  const [add, setAdd] = useState(false);
  const [run, busy] = useAction();
  if (id) return <Detail id={id} back={() => setId(undefined)} />;
  return (
    <Page title="Business" about="Find an idea, check it against evidence, then plan and run it." actions={<><button onClick={() => setAdd(true)}>Add my own</button><button className="primary" onClick={() => setIdea(true)}><Dices size={16} /> Random generate business</button></>}>
      {error && <p className="error">{error}</p>}
      {data && !data.length && <Empty icon={<BriefcaseBusiness size={28} />} title="No businesses yet">Generate one and Lunaria researches the market, competitors, suppliers and costs, then writes the plan, the website and the roadmap.</Empty>}
      <ul className="tiles">
        {data?.map((b) => (
          <li key={b.id}><button className="card tile" onClick={() => setId(b.id)}>
            <Status kind={b.status === "active" ? "good" : b.status === "closed" || b.status === "paused" ? "idle" : "warn"}>{cap(b.status)}</Status>
            <h2>{b.name}</h2><p>{b.tagline}</p>
            {jobs(state.running, b.id).length > 0 ? <span className="working muted"><i className="presence working" />Working</span> : !!b.auto && <small className="muted">Automatic</small>}
            <small className="muted">{b.verified} verified facts, {b.estimates} estimates, {b.open_tasks} open tasks</small>
          </button></li>
        ))}
      </ul>
      {idea && (
        <Modal title="Random generate business" onClose={() => setIdea(false)}>
          <form onSubmit={submit((v) => run(() => call("business_generate", { hint: v.hint, auto: !!v.auto })).then((r) => r && (setIdea(false), setId(+r))))}>
            <p>Lunaria picks a field at random, compares ideas, researches the best one and prepares everything up to launch.</p>
            <Field label="Wishes (optional)" hint="Budget, place, skills, hours per week, or things to avoid."><textarea name="hint" rows={4} autoFocus /></Field>
            <label className="row"><input type="checkbox" className="check" name="auto" /> Fully automatic: Lunaria starts without money, prepares everything and keeps working without pause. It can spend only what the business earns</label>
            {state.settings.search.engine === "duckduckgo" && <p className="muted">Research needs many searches, and DuckDuckGo often refuses them. A Brave Search key or your own SearXNG gives more verified facts. <button type="button" className="quiet" onClick={() => go("settings", "advanced")}>Set up search</button></p>}
            <footer><button className="primary" disabled={busy}><Dices size={16} /> Generate</button></footer>
          </form>
        </Modal>
      )}
      {add && (
        <Modal title="Add a business" onClose={() => setAdd(false)}>
          <form onSubmit={submit((v) => run(() => call("business_save", v)).then((r) => r && setAdd(false)))}>
            <Field label="Name"><input name="name" required autoFocus /></Field>
            <Field label="In one sentence"><input name="tagline" /></Field>
            <Field label="Description"><textarea name="summary" rows={4} /></Field>
            <Field label="Status"><select name="status">{STATUS.map((s) => <option key={s} value={s}>{cap(s)}</option>)}</select></Field>
            <footer><button className="primary" disabled={busy}>Add</button></footer>
          </form>
        </Modal>
      )}
    </Page>
  );
}

function Detail({ id, back }: { id: number; back: () => void }) {
  const { state, go } = useApp();
  const { data: b, error } = useData<Row>("business", { id }, ["businesses", "tasks", "milestones", "facts", "files", "money"]);
  const { data: boards } = useData<Row[]>("dashboards", {}, ["dashboards"]);
  const [run, busy] = useAction();
  const [form, setForm] = useState<"kpi" | "milestone" | "money">();
  if (!b) return <Page title="Business" actions={<button onClick={back}><ArrowLeft size={16} /> All businesses</button>}>{error && <p className="error">{error}</p>}</Page>;
  const save = (v: Row) => run(() => call("business_save", { id, ...v }));
  const active = jobs(state.running, id);
  const next = b.stages.findIndex((s: Row) => !s.done);
  const mine = (t: Row) => t.status !== "done" && /^(You|Tu): /.test(t.title);
  const board = boards?.find((d) => d.business_id === id);
  return (
    <Page title={b.name} about={b.tagline} actions={
      <>
        <button onClick={back}><ArrowLeft size={16} /> All businesses</button>
        <select aria-label="Status" value={b.status} onChange={(e) => save({ status: e.target.value })}>{STATUS.map((s) => <option key={s} value={s}>{cap(s)}</option>)}</select>
        <button className="primary" disabled={busy || b.busy} onClick={() => run(() => call("business_next", { id }))}>{b.built ? "Next step" : "Continue the plan"}</button>
      </>}>
      {b.summary && <p className="lead">{b.summary}</p>}
      <div className="split">
        <div>
          <Work id={id} active={active} busy={b.busy} />
          <section>
            <h2>Tasks</h2>
            {!b.tasks.length && <p className="muted">No tasks.</p>}
            {b.tasks.some(mine) && <p className="muted">Tasks that start with "You" need your identity or an account. Lunaria cannot do them for you.</p>}
            <ul className="rows">{[...b.tasks.filter(mine), ...b.tasks.filter((t: Row) => !mine(t))].map((t: Row) => <li key={t.id} className="row"><input type="checkbox" className="check" aria-label={`Mark ${t.title} done`} checked={t.status === "done"} onChange={() => run(() => call("task_save", { id: t.id, status: t.status === "done" ? "open" : "done" }))} /><span className="item"><span>{t.title}{mine(t) && t.notes && <small className="muted">{t.notes}</small>}</span><time>{when(t.due)}</time></span></li>)}</ul>
          </section>
          <details className="fold">
            <summary><ChevronRight size={16} /><h2>Findings</h2><span className="muted">{b.facts.length}</span></summary>
            {!b.facts.length && <p className="muted">No research recorded yet.</p>}
            <ul className="rows">
              {b.facts.map((f: Row) => (
                <li key={f.id} className="row">
                  <div className="item"><span>{f.claim}<small className="muted">{cap(f.kind)}{f.source_url && <>, <a href={f.source_url} onClick={(e) => (e.preventDefault(), run(() => call("file_open", { path: f.source_url })))}>{hostname(f.source_url)}</a></>}</small></span>
                    <Status kind={f.status === "verified" ? "good" : "warn"}>{f.status === "verified" ? "Verified quote" : "Estimate"}</Status></div>
                  <DeleteButton what="finding" onDelete={() => remove("facts", f.id)}><Trash2 size={16} /></DeleteButton>
                </li>
              ))}
            </ul>
          </details>
          <details className="fold">
            <summary><ChevronRight size={16} /><h2>History</h2></summary>
            <ul className="plain log">{b.log.map((l: Row, i: number) => <li key={i}><time>{when(l.ts)}</time><span>{l.entry}</span></li>)}</ul>
          </details>
        </div>
        <aside>
          <section className="card">
            <Line title="Fully automatic" about="Lunaria prepares everything, launches and keeps working without pause while the computer is on. It starts without money and can spend only what the business earns.">
              <Toggle on={!!b.auto} disabled={busy} label="Fully automatic" onChange={(on) => run(() => call("business_auto", { id, on }))} />
            </Line>
            <button onClick={() => run(() => call("business_browser"))}>Open its browser</button>
            <p className="muted">Businesses share a separate browser, without your cards and sign-ins. Your Firefox is not one of their tools. Sign in here to accounts made for a business.</p>
            {!!b.auto && ["paused", "closed"].includes(b.status) && <p className="muted">Nothing happens while the status is paused or closed.</p>}
            {!!b.auto && !b.busy && b.auto_next * 1000 > Date.now() && <small className="muted">The last step failed. Next try: {when(b.auto_next)}</small>}
          </section>
          <section className="card">
            <div className="row spread"><h2>Money</h2><button onClick={() => setForm("money")}>Record</button></div>
            <p className="row spread"><span>Available</span><b className="num">{euro(b.available_cents)}</b></p>
            <ul className="plain">{b.money.map((m: Row) => (
              <li key={m.id}>
                <div className="row spread"><span>{m.what}</span><span className="num">{euro(m.cents)}</span></div>
                {m.status === "reported" ? <div className="row"><small className="muted grow">Did this payment arrive?</small><button onClick={() => run(() => call("business_money_confirm", { id: m.id }))}>Yes</button><button onClick={() => run(() => remove("money", m.id))}>No</button></div>
                  : m.status === "reserved" && <div className="row"><small className="muted grow">Reserved, not paid yet</small><button onClick={() => run(() => remove("money", m.id))}>Release</button></div>}
              </li>
            ))}</ul>
          </section>
          {!b.built && <section className="card">
            <h2>Plan</h2>
            <ol className="stages">{b.stages.map((s: Row, i: number) => <li key={s.title} className={s.done ? "muted" : ""}>{s.done ? <Check size={16} aria-label="Done" /> : b.busy && i === next ? <LoaderCircle size={16} className="spin" aria-label="Working" /> : <Circle size={16} aria-label="To do" />}{s.title}</li>)}</ol>
          </section>}
          <section className="card">
            <div className="row spread"><h2>KPIs</h2><button onClick={() => setForm("kpi")}>Record</button></div>
            {!b.kpis.length && <p className="muted">Record real figures to track progress.</p>}
            <ul className="plain">{b.kpis.map((k: Row) => <li key={k.id} className="row spread"><span>{k.name}</span><span className="num">{k.latest_actual == null ? <span className="muted">No actual value</span> : <b>{number(k.latest_actual)} {k.unit}</b>}{k.target != null && <small className="muted"> of {number(k.target)}</small>}</span></li>)}</ul>
            {board && <button className="quiet" onClick={() => go("dashboards", board.id)}>Open dashboard</button>}
          </section>
          <section className="card">
            <div className="row spread"><h2>Milestones</h2><button onClick={() => setForm("milestone")}>Add</button></div>
            <ul className="plain">{b.milestones.map((m: Row) => <li key={m.id} className="row"><button className={`tick${m.done ? " on" : ""}`} role="checkbox" aria-checked={!!m.done} aria-label={m.title} onClick={() => run(() => call("milestone_save", { id: m.id, business_id: id, title: m.title, done: !m.done }))}>{!!m.done && <Check size={16} />}</button><span className="grow">{m.title}</span><time>{m.due}</time></li>)}</ul>
          </section>
          <section className="card">
            <h2>Files</h2>
            <ul className="plain">{b.files.map((f: Row) => <li key={f.path}><button className="item" onClick={() => f.dir ? go("files", f.path) : run(() => call("file_open", { path: f.path }))}><span>{f.name}</span></button></li>)}</ul>
            <button className="quiet" onClick={() => go("files", b.folder)}><Folder size={16} /> Open folder</button>
          </section>
          <DeleteRow id={id} name={b.name} back={back} />
        </aside>
      </div>
      {form && (
        <Modal title={form === "kpi" ? "Record a KPI" : form === "money" ? "Record money" : "Add a milestone"} onClose={() => setForm(undefined)}>
          {form === "kpi" ? (
            <form onSubmit={submit((v) => run(() => call("kpi_record", { business_id: id, name: v.name, unit: v.unit || undefined, value: +v.value, day: v.day || undefined, target: v.target ? +v.target : undefined, source: v.source })).then((r) => r && setForm(undefined)))}>
              <Field label="Name"><input name="name" list="kpis" required autoFocus /></Field><datalist id="kpis">{b.kpis.map((k: Row) => <option key={k.id} value={k.name} />)}</datalist>
              <div className="grid2">
                <Field label="Value"><input name="value" type="number" step="any" required /></Field>
                <Field label="Unit"><input name="unit" placeholder="EUR" /></Field>
                <Field label="Day"><input name="day" type="date" /></Field>
                <Field label="Target"><input name="target" type="number" step="any" /></Field>
              </div>
              <Field label="This figure is"><select name="source"><option value="actual">Actual, measured</option><option value="estimate">An estimate</option></select></Field>
              <footer><button className="primary" disabled={busy}>Save</button></footer>
            </form>
          ) : form === "money" ? (
            <form onSubmit={submit((v) => run(() => call("business_money", { id, kind: v.kind, amount: +v.amount, what: v.what })).then((r) => r !== undefined && setForm(undefined)))}>
              <Field label="Type"><select name="kind"><option value="income">Received</option><option value="expense">Spent</option></select></Field>
              <Field label="Euros"><input name="amount" type="number" min="0.01" step="0.01" required autoFocus /></Field>
              <Field label="What for"><input name="what" required /></Field>
              <footer><button className="primary" disabled={busy}>Save</button></footer>
            </form>
          ) : (
            <form onSubmit={submit((v) => run(() => call("milestone_save", { business_id: id, ...v })).then((r) => r && setForm(undefined)))}>
              <Field label="Title"><input name="title" required autoFocus /></Field>
              <Field label="Due"><input name="due" type="date" /></Field>
              <footer><button className="primary" disabled={busy}>Save</button></footer>
            </form>
          )}
        </Modal>
      )}
    </Page>
  );
}

/** The conversation of one business. It never mixes with the main one. */
function Work({ id, active, busy }: { id: number; active: Row[]; busy: boolean }) {
  const { state, toast } = useApp();
  // shortcut: shows the last 80 entries, add "Show earlier messages" as in the Assistant when someone needs more.
  const { data, error } = useData<Row[]>("messages", { conv: `business-${id}` }, ["messages"]);
  const [draft, setDraft] = useState("");
  const [doing, setDoing] = useState("");
  const [run] = useAction();
  const box = useRef<HTMLDivElement>(null);
  const ours = (d: Row) => jobs([d], id).length > 0;
  useEvent("step", (d) => ours(d) && d.status === "running" && setDoing(label(d.name)));
  useEvent("run", (d) => ours(d) && setDoing(""));
  useLayoutEffect(() => { if (box.current) box.current.scrollTop = box.current.scrollHeight; }, [data]);
  const send = () => {
    const text = draft.trim();
    if (!text) return;
    setDraft("");
    call("business_talk", { id, text }).catch((e) => { setDraft(text); toast(e.message, true); });
  };
  const items = timeline(data ?? []);
  return (
    <section>
      <h2>Work</h2>
      {error && <p className="error">{error}</p>}
      <div className="work" ref={box}>
        {data && !items.length && !busy && <p className="muted">Ask for something below, or press the button at the top. Everything about this business stays here.</p>}
        {items.map((m) => m.kind === "steps" ? <Steps key={`s${m.id}`} item={m} live={active.some((r) => r.id === m.run)} /> : (
          <article key={m.id} className={`msg ${m.kind}`} aria-label={m.kind === "user" ? "You" : "Lunaria"}>
            {m.images.map((i, n) => <img key={n} src={i} alt="Attached image" />)}
            {m.kind === "user" ? <p translate="no">{m.text}</p> : <Text>{m.text}</Text>}
            <time>{when(m.created)}</time>
          </article>
        ))}
      </div>
      {active.map((r) => (
        <div key={r.id} className="row spread">
          <div className="row"><Working since={r.started} waiting={state.approvals.some((a: Row) => a.run === r.id)} /><span className="muted">{/This step: (.+?)\./.exec(r.goal)?.[1]}</span><span className="muted">{doing}</span></div>
          <button onClick={() => run(() => call("stop", { id: r.id }))}>Stop</button>
        </div>
      ))}
      <div className="composer card row">
        <textarea rows={1} value={draft} aria-label="Message" placeholder="Ask or decide something about this business" onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); send(); } }} />
        <button className="send" aria-label="Send" title="Send" disabled={!draft.trim()} onClick={send}><ArrowUp size={18} /></button>
      </div>
    </section>
  );
}

const DeleteRow = ({ id, name, back }: { id: number; name: string; back: () => void }) => (
  <div className="row muted">Delete this business<DeleteButton what={name} onDelete={() => remove("businesses", id).then(back)}><Trash2 size={16} /></DeleteButton></div>
);
const hostname = (u: string) => { try { return new URL(u).hostname; } catch { return u; } };
