import { AlarmClock, Play, Trash2 } from "lucide-react";
import { useState } from "react";
import { call, type Row, useData } from "../api";
import { DeleteButton, Empty, Field, Modal, Page, remove, submit, Toggle, useAction } from "../ui";
import { parse, when } from "../util";

const EVENTS: Record<string, string> = { "message.received": "a message arrives", "task.done": "a task is completed", "file.indexed": "files are indexed", "kpi.recorded": "a KPI is recorded", "clip.created": "a Black Box clip is saved" };

function describe(t: Row): string {
  if (t.type === "event") return `When ${EVENTS[t.event] ?? t.event}${t.contains ? ` and contains "${t.contains}"` : ""}`;
  if (t.type === "random") return `At a random moment, every ${t.min_hours} to ${t.max_hours} hours`;
  if (t.type === "every") return `Every ${t.minutes} minutes`;
  if (t.type === "at") return `Once, ${t.time.replace("T", " ")}`;
  const m = /^(\d+) (\d+) \* \* (\S+)$/.exec(t.expr ?? "");
  if (!m) return `Schedule ${t.expr}`;
  const days: Record<string, string> = { "*": "Every day", "1-5": "Every weekday", "1": "Every Monday", "2": "Every Tuesday", "3": "Every Wednesday", "4": "Every Thursday", "5": "Every Friday", "6": "Every Saturday", "0": "Every Sunday" };
  return `${days[m[3]] ?? `Days ${m[3]}`} at ${m[2].padStart(2, "0")}:${m[1].padStart(2, "0")}`;
}

export default function Automations() {
  const { data, error } = useData<Row[]>("automations", {}, ["automations", "run"]);
  const [edit, setEdit] = useState<Row>();
  const [run] = useAction();
  return (
    <Page title="Automations" about="Work that Velatura starts by itself, at a time or when something happens. Nothing runs while the app is closed." actions={<button className="primary" onClick={() => setEdit({ trigger: { type: "cron", expr: "0 8 * * *" } })}>New automation</button>}>
      {error && <p className="error">{error}</p>}
      {data && !data.length && <Empty icon={<AlarmClock size={28} />} title="No automations" />}
      <ul className="rows">
        {data?.map((a) => {
          const t = parse<Row>(a.trigger, {});
          return (
            <li key={a.id} className="row">
              <button className="item" onClick={() => setEdit({ ...a, trigger: t })}>
                <span><b>{a.name}</b><small className="muted">{describe(t)}{a.enabled && a.next_run ? `. Next: ${when(a.next_run)}` : ""}</small></span>
                {a.last_status && <small className={a.last_status.startsWith("failed") ? "bad-text" : "muted"}>{a.last_status === "running" ? "Running" : `Last run ${when(a.last_run)}${a.last_status.startsWith("failed") ? ", failed" : ""}`}</small>}
              </button>
              <button className="icon" aria-label={`Run ${a.name} now`} title="Run now" onClick={() => run(() => call("automation_run", { id: a.id }), "Started.")}><Play size={16} /></button>
              <Toggle label={`${a.name} on`} on={!!a.enabled} onChange={(on) => run(() => call("automation_save", { id: a.id, name: a.name, prompt: a.prompt, trigger: t, enabled: on }))} />
              <DeleteButton what="automation" onDelete={() => remove("automations", a.id)}><Trash2 size={16} /></DeleteButton>
            </li>
          );
        })}
      </ul>
      {edit && <Editor a={edit} onClose={() => setEdit(undefined)} />}
    </Page>
  );
}

function Editor({ a, onClose }: { a: Row; onClose: () => void }) {
  const [run, busy] = useAction();
  const m = /^(\d+) (\d+) \* \* (\*|1-5|\d)$/.exec(a.trigger.expr ?? "");
  const [kind, setKind] = useState(a.trigger.type === "cron" ? (m ? "daily" : "cron") : a.trigger.type);
  return (
    <Modal title={a.id ? "Automation" : "New automation"} onClose={onClose}>
      <form onSubmit={submit((v) => {
        const [h, min] = (v.time ?? "").split(":");
        const trigger = kind === "daily" ? { type: "cron", expr: `${+min} ${+h} * * ${v.days}` } : kind === "cron" ? { type: "cron", expr: v.expr } : kind === "every" ? { type: "every", minutes: +v.minutes } : kind === "random" ? { type: "random", min_hours: +v.min_hours, max_hours: +v.max_hours } : kind === "at" ? { type: "at", time: v.at } : { type: "event", event: v.event, ...(v.contains ? { contains: v.contains } : {}) };
        run(() => call("automation_save", { ...(a.id ? { id: a.id } : {}), name: v.name, prompt: v.prompt, trigger, enabled: a.id ? !!a.enabled : true })).then((r) => r && onClose());
      })}>
        <Field label="Name"><input name="name" defaultValue={a.name} required autoFocus /></Field>
        <Field label="Starts"><select value={kind} onChange={(e) => setKind(e.target.value)}><option value="daily">At a time of day</option><option value="every">Again and again</option><option value="random">At random moments</option><option value="at">Once</option><option value="event">When something happens</option><option value="cron">Cron expression</option></select></Field>
        <div className="grid2">
          {kind === "daily" && <><Field label="Time"><input name="time" type="time" required defaultValue={m ? `${m[2].padStart(2, "0")}:${m[1].padStart(2, "0")}` : "08:00"} /></Field>
            <Field label="Days"><select name="days" defaultValue={m?.[3] ?? "*"}><option value="*">Every day</option><option value="1-5">Weekdays</option>{["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"].map((d, i) => <option key={d} value={i}>{d}</option>)}</select></Field></>}
          {kind === "every" && <Field label="Minutes between runs"><input name="minutes" type="number" min={5} defaultValue={a.trigger.minutes ?? 60} required /></Field>}
          {kind === "random" && <><Field label="At least, in hours"><input name="min_hours" type="number" min={1} defaultValue={a.trigger.min_hours ?? 20} required /></Field><Field label="At most, in hours"><input name="max_hours" type="number" min={2} defaultValue={a.trigger.max_hours ?? 70} required /></Field></>}
          {kind === "at" && <Field label="When"><input name="at" type="datetime-local" defaultValue={a.trigger.time} required /></Field>}
          {kind === "cron" && <Field label="Expression" hint="Minute, hour, day, month, weekday"><input name="expr" defaultValue={a.trigger.expr} required /></Field>}
          {kind === "event" && <><Field label="When"><select name="event" defaultValue={a.trigger.event}>{Object.entries(EVENTS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}</select></Field><Field label="Only if it contains"><input name="contains" defaultValue={a.trigger.contains} /></Field></>}
        </div>
        <Field label="What should Velatura do?"><textarea name="prompt" rows={6} defaultValue={a.prompt} required /></Field>
        <footer><button className="primary" disabled={busy}>Save</button></footer>
      </form>
    </Modal>
  );
}
