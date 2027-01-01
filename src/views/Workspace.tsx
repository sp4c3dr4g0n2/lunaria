import { Play, Square } from "lucide-react";
import { useState } from "react";
import { call, type Row, useData } from "../api";
import { Empty, Field, Modal, Page, Status, submit, Text, useAction, useApp } from "../ui";
import { label, number, parse, when } from "../util";

const KIND: Record<string, string> = { chat: "Conversation", background: "Background task", automation: "Automation", business: "Business lab", voice: "Voice" };
const STATUS: Record<string, ["good" | "warn" | "bad" | "idle", string]> = { running: ["warn", "Running"], done: ["good", "Done"], failed: ["bad", "Failed"], cancelled: ["idle", "Stopped"], interrupted: ["warn", "Interrupted"] };

/** The first line of what was asked; steps of a generated business have a short name instead. */
const goal = (r: Row): string => { const step = /^You are building business \d+.*?This step: (.+?)\./.exec(r.goal); return step ? `Business plan, ${step[1]}` : r.goal.split("\n")[0]; };

export default function Workspace() {
  const { state, go } = useApp();
  const { data: runs } = useData<Row[]>("runs", {}, ["run"]);
  const { data: tasks } = useData<Row[]>("tasks", {}, ["tasks"]);
  const [day] = useState(() => { const d = new Date(); return { from: Math.floor(+d / 1000), to: Math.floor(+new Date(d.getFullYear(), d.getMonth(), d.getDate() + 2) / 1000) }; });
  const { data: events } = useData<Row[]>("events", day, ["events"]);
  const [open, setOpen] = useState<string>();
  const [adding, setAdding] = useState(false);
  const [run, busy] = useAction();
  const due = (tasks ?? []).filter((t) => t.status !== "done" && t.due && t.due < day.to);
  const running = (runs ?? []).filter((r) => r.status === "running");
  const past = (runs ?? []).filter((r) => r.status !== "running");

  return (
    <Page title="Workspace" about="What is happening now, and everything Velatura has done." actions={<button className="primary" onClick={() => setAdding(true)}>New background task</button>}>
      <div className="split-even">
        <section className="card">
          <h2>Next up</h2>
          {!events?.length && !due.length && <p className="muted">Nothing scheduled or due until tomorrow night.</p>}
          <ul className="plain">
            {events?.map((e) => <li key={`e${e.id}`}><button className="item" onClick={() => go("calendar")}><span>{e.title}</span><time>{when(e.starts)}</time></button></li>)}
            {due.map((t) => <li key={`t${t.id}`}><button className="item" onClick={() => go("tasks")}><span>{t.title}</span><time className={t.due * 1000 < Date.now() ? "bad-text" : ""}>{t.due * 1000 < Date.now() ? "Overdue, " : "Due "}{when(t.due)}</time></button></li>)}
          </ul>
        </section>
        <section className="card">
          <h2>Running</h2>
          {!running.length && <p className="muted">No work in progress.</p>}
          <ul className="plain">
            {running.map((r) => (
              <li key={r.id} className="row">
                <button className="item" onClick={() => setOpen(r.id)}><span className="clamp">{goal(r)}</span><time>{KIND[r.kind] ?? r.kind}</time></button>
                <button className="icon" aria-label="Stop" title="Stop" onClick={() => run(() => call("stop", { id: r.id }))}><Square size={15} /></button>
              </li>
            ))}
          </ul>
        </section>
      </div>
      <section>
        <h2>History</h2>
        {runs && !past.length && <Empty title="No history yet">Finished work appears here with every step it took.</Empty>}
        <ul className="rows">
          {past.map((r) => (
            <li key={r.id}>
              <button className="item" onClick={() => setOpen(r.id)}>
                <span><b className="clamp1">{goal(r)}</b><small className="muted">{KIND[r.kind] ?? r.kind}{r.model && `, ${r.model}`}</small></span>
                <Status kind={STATUS[r.status]?.[0] ?? "idle"}>{STATUS[r.status]?.[1] ?? r.status}</Status>
                <time>{when(r.started)}</time>
              </button>
            </li>
          ))}
        </ul>
      </section>
      {open && <Run id={open} onClose={() => setOpen(undefined)} />}
      {adding && (
        <Modal title="New background task" onClose={() => setAdding(false)}>
          <form onSubmit={submit((v) => run(() => call("background", v), "Started. The result will appear in the conversation.").then(() => setAdding(false)))}>
            <Field label="Name"><input name="title" required maxLength={80} autoFocus /></Field>
            <Field label="What should be done?" hint={`Files are saved in ${state.workspace}`}><textarea name="text" required rows={6} /></Field>
            <footer><button className="primary" disabled={busy}>Start</button></footer>
          </form>
        </Modal>
      )}
    </Page>
  );
}

function Run({ id, onClose }: { id: string; onClose: () => void }) {
  const { data: r, error } = useData<Row>("run", { id }, ["run", "step"]);
  const { data: msgs } = useData<Row[]>(r && r.conv !== "main" ? "messages" : null, { conv: r?.conv }, ["messages"]);
  const [run, busy] = useAction();
  const answer = msgs?.filter((m) => m.role === "assistant" && m.content).at(-1)?.content;
  const plan = parse<Row[]>(r?.plan, []);
  return (
    <Modal title="Task details" onClose={onClose} wide>
      {error && <p className="error">{error}</p>}
      {r && (
        <>
          <p className="goal">{goal(r)}</p>
          <p className="muted">{STATUS[r.status]?.[1]} {when(r.started)}{r.ended && `, took ${r.ended - r.started} s`}. {number(r.tokens_in + r.tokens_out)} tokens{r.cost > 0 && `, about $${r.cost.toFixed(4)}`}.</p>
          {r.error && <p className="error">{r.error}</p>}
          {plan.length > 0 && <ol className="plan">{plan.map((s, i) => <li key={i} className={s.status}>{s.title} <span className="muted">{s.status}</span></li>)}</ol>}
          {answer && <Text>{answer}</Text>}
          <h3>Steps</h3>
          {!r.steps.length && <p className="muted">No tools were used.</p>}
          <ul className="plain">
            {r.steps.map((s: Row, i: number) => (
              <li key={i}><details><summary>{label(s.name)} <span className={s.status === "error" ? "bad-text" : "muted"}>{s.status === "error" ? "failed" : `${(s.ms / 1000).toFixed(1)} s`}</span></summary><pre>{s.input}</pre><pre>{s.output}</pre></details></li>
            ))}
          </ul>
          {["interrupted", "failed", "cancelled"].includes(r.status) && <footer><button className="primary" disabled={busy} onClick={() => run(() => call("run_resume", { id }), "Continuing from the last step.").then(onClose)}><Play size={15} /> Continue</button></footer>}
        </>
      )}
    </Modal>
  );
}
