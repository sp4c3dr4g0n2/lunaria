import { ArrowLeft, BriefcaseBusiness, Check, Dices, Folder, Trash2 } from "lucide-react";
import { useState } from "react";
import { call, type Row, useData } from "../api";
import { DeleteButton, Empty, Field, Modal, Page, remove, Status, submit, useAction, useApp } from "../ui";
import { number, when } from "../util";

const STATUS = ["idea", "validating", "building", "active", "paused", "closed"];
const cap = (s: string) => s.replace(/^./, (c) => c.toUpperCase());

export default function Business() {
  const { arg, go, state } = useApp();
  const [id, setId] = useState<number | undefined>(arg);
  const { data, error } = useData<Row[]>("businesses", {}, ["businesses", "tasks"]);
  const [idea, setIdea] = useState(false);
  const [add, setAdd] = useState(false);
  const [run, busy] = useAction();
  if (id) return <Detail id={id} back={() => setId(undefined)} />;
  const working = state.running.filter((r: Row) => r.kind === "business");
  return (
    <Page title="Business" about="Find an idea, check it against evidence, then plan and run it." actions={<><button onClick={() => setAdd(true)}>Add my own</button><button className="primary" onClick={() => setIdea(true)}><Dices size={17} /> Random generate business</button></>}>
      {error && <p className="error">{error}</p>}
      {working.map((r: Row) => <button key={r.id} className="banner" onClick={() => go("workspace")}><i className="presence working" />Researching a new business, started {when(r.started)}. You can keep working.</button>)}
      {data && !data.length && !working.length && <Empty icon={<BriefcaseBusiness size={28} />} title="No businesses yet">Generate one and Velatura researches the market, competitors, suppliers and costs, then writes the plan, the website and the roadmap.</Empty>}
      <ul className="tiles">
        {data?.map((b) => (
          <li key={b.id}><button className="card tile" onClick={() => setId(b.id)}>
            <Status kind={b.status === "active" ? "good" : b.status === "closed" || b.status === "paused" ? "idle" : "warn"}>{cap(b.status)}</Status>
            <h2>{b.name}</h2><p>{b.tagline}</p>
            <small className="muted">{b.verified} verified facts, {b.estimates} estimates, {b.open_tasks} open tasks</small>
          </button></li>
        ))}
      </ul>
      {idea && (
        <Modal title="Random generate business" onClose={() => setIdea(false)}>
          <form onSubmit={submit((v) => run(() => call("business_generate", v), "Research started. The report will appear in the conversation.").then((r) => r && setIdea(false)))}>
            <p>Velatura picks a field at random, compares ideas, researches the best one and prepares everything up to launch. It does not register, buy or publish anything.</p>
            <Field label="Wishes (optional)" hint="Budget, place, skills, hours per week, or things to avoid."><textarea name="hint" rows={4} autoFocus /></Field>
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
  const { ask, go } = useApp();
  const { data: b, error } = useData<Row>("business", { id }, ["businesses", "tasks", "milestones", "facts", "files"]);
  const { data: boards } = useData<Row[]>("dashboards", {}, ["dashboards"]);
  const [run, busy] = useAction();
  const [form, setForm] = useState<"kpi" | "milestone">();
  if (!b) return <Page title="Business" actions={<button onClick={back}><ArrowLeft size={16} /> All businesses</button>}>{error && <p className="error">{error}</p>}</Page>;
  const save = (v: Row) => run(() => call("business_save", { id, ...v }));
  const board = boards?.find((d) => d.business_id === id);
  return (
    <Page title={b.name} about={b.tagline} actions={
      <>
        <button onClick={back}><ArrowLeft size={16} /> All businesses</button>
        <select aria-label="Status" value={b.status} onChange={(e) => save({ status: e.target.value })}>{STATUS.map((s) => <option key={s} value={s}>{cap(s)}</option>)}</select>
        <button className="primary" onClick={() => ask(`Look at my business ${b.name} (id ${id}) with business_get. Tell me the most useful next step and do it.`)}>Next step</button>
      </>}>
      {b.summary && <p className="lead">{b.summary}</p>}
      <div className="split">
        <div>
          <section>
            <h2>Findings</h2>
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
          </section>
          <section>
            <h2>Tasks</h2>
            {!b.tasks.length && <p className="muted">No tasks.</p>}
            <ul className="rows">{b.tasks.map((t: Row) => <li key={t.id} className="row"><input type="checkbox" className="check" aria-label={`Mark ${t.title} done`} checked={t.status === "done"} onChange={() => run(() => call("task_save", { id: t.id, status: t.status === "done" ? "open" : "done" }))} /><span className="item">{t.title}<time>{when(t.due)}</time></span></li>)}</ul>
          </section>
          <section>
            <h2>History</h2>
            <ul className="plain log">{b.log.map((l: Row, i: number) => <li key={i}><time>{when(l.ts)}</time>{l.entry}</li>)}</ul>
          </section>
        </div>
        <aside>
          <section className="card">
            <div className="row spread"><h2>KPIs</h2><button onClick={() => setForm("kpi")}>Record</button></div>
            {!b.kpis.length && <p className="muted">Record real figures to track progress.</p>}
            <ul className="plain">{b.kpis.map((k: Row) => <li key={k.id} className="row spread"><span>{k.name}</span><span className="num">{k.latest_actual == null ? <span className="muted">No actual value</span> : <b>{number(k.latest_actual)} {k.unit}</b>}{k.target != null && <small className="muted"> of {number(k.target)}</small>}</span></li>)}</ul>
            {board && <button className="quiet" onClick={() => go("dashboards", board.id)}>Open dashboard</button>}
          </section>
          <section className="card">
            <div className="row spread"><h2>Milestones</h2><button onClick={() => setForm("milestone")}>Add</button></div>
            <ul className="plain">{b.milestones.map((m: Row) => <li key={m.id} className="row"><button className={`tick${m.done ? " on" : ""}`} role="checkbox" aria-checked={!!m.done} aria-label={m.title} onClick={() => run(() => call("milestone_save", { id: m.id, business_id: id, title: m.title, done: !m.done }))}>{!!m.done && <Check size={13} />}</button><span className="grow">{m.title}</span><time>{m.due}</time></li>)}</ul>
          </section>
          <section className="card">
            <h2>Files</h2>
            <ul className="plain">{b.files.map((f: Row) => <li key={f.path}><button className="item" onClick={() => f.dir ? go("files", f.path) : run(() => call("file_open", { path: f.path }))}><span>{f.name}</span></button></li>)}</ul>
            <button className="quiet" onClick={() => go("files", b.folder)}><Folder size={15} /> Open folder</button>
          </section>
          <DeleteRow id={id} name={b.name} back={back} />
        </aside>
      </div>
      {form && (
        <Modal title={form === "kpi" ? "Record a KPI" : "Add a milestone"} onClose={() => setForm(undefined)}>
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

const DeleteRow = ({ id, name, back }: { id: number; name: string; back: () => void }) => (
  <div className="row muted">Delete this business<DeleteButton what={name} onDelete={() => remove("businesses", id).then(back)}><Trash2 size={16} /></DeleteButton></div>
);
const hostname = (u: string) => { try { return new URL(u).hostname; } catch { return u; } };
