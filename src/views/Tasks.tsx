import { Flag, ListChecks, Mail, Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { call, type Row, useData } from "../api";
import { DeleteButton, Empty, Field, Modal, Page, remove, Segmented, submit, useAction } from "../ui";
import { fromTs, when } from "../util";

export default function Tasks() {
  const { data, error } = useData<Row[]>("tasks", {}, ["tasks"]);
  const [show, setShow] = useState<"open" | "done">("open");
  const [edit, setEdit] = useState<Row>();
  const [title, setTitle] = useState("");
  const [run, busy] = useAction();
  const rows = (data ?? []).filter((t) => (t.status === "done") === (show === "done"));
  const now = Date.now() / 1000;
  const midnight = new Date().setHours(24, 0, 0, 0) / 1000;
  const groups: [string, Row[]][] = show === "done" ? [["", rows]] : [
    ["Overdue", rows.filter((t) => t.due && t.due < now)],
    ["Today", rows.filter((t) => t.due && t.due >= now && t.due < midnight)],
    ["Later", rows.filter((t) => t.due && t.due >= midnight)],
    ["No date", rows.filter((t) => !t.due)],
  ];
  return (
    <Page title="Tasks" about="Your tasks and the promises found in your messages." actions={<Segmented label="Show" value={show} onChange={setShow} options={[["open", "To do"], ["done", "Done"]]} />}>
      <form className="search" onSubmit={(e) => { e.preventDefault(); if (title.trim()) run(() => call("task_save", { title })).then((r) => r && setTitle("")); }}>
        <Plus size={17} /><input value={title} onChange={(e) => setTitle(e.target.value)} placeholder="Add a task" aria-label="Add a task" disabled={busy} />
      </form>
      {error && <p className="error">{error}</p>}
      {data && !rows.length && <Empty icon={<ListChecks size={28} />} title={show === "open" ? "Nothing to do" : "Nothing done yet"}>{show === "open" && "Add a task above, or ask Velatura to find commitments in your messages."}</Empty>}
      {groups.filter((g) => g[1].length).map(([name, list]) => (
        <section key={name}>
          {name && <h2 className={name === "Overdue" ? "bad-text" : ""}>{name}</h2>}
          <ul className="rows">
            {list.map((t) => (
              <li key={t.id} className="row">
                <input type="checkbox" className="check" checked={t.status === "done"} aria-label={`Mark ${t.title} ${t.status === "done" ? "open" : "done"}`} onChange={() => run(() => call("task_save", { id: t.id, status: t.status === "done" ? "open" : "done" }))} />
                <button className="item" onClick={() => setEdit(t)}>
                  <span><b>{t.title}</b>{(t.notes || t.business || t.contact) && <small className="muted clamp">{[t.business, t.contact, t.notes].filter(Boolean).join(", ")}</small>}</span>
                  {t.source === "message" && <Mail size={15} aria-label="From a message" />}
                  {t.priority === 1 && <Flag size={15} className="bad-text" aria-label="High priority" />}
                  {t.status === "doing" && <small className="muted">In progress</small>}
                  <time>{when(t.due)}</time>
                </button>
                <DeleteButton what="task" onDelete={() => remove("tasks", t.id)}><Trash2 size={16} /></DeleteButton>
              </li>
            ))}
          </ul>
        </section>
      ))}
      {edit && (
        <Modal title="Task" onClose={() => setEdit(undefined)}>
          <form onSubmit={submit((v) => run(() => call("task_save", { ...v, id: edit.id, priority: +v.priority })).then((r) => r && setEdit(undefined)))}>
            <Field label="Title"><input name="title" defaultValue={edit.title} required /></Field>
            <Field label="Notes"><textarea name="notes" rows={4} defaultValue={edit.notes} /></Field>
            <div className="grid2">
              <Field label="Due"><input name="due" type="datetime-local" defaultValue={fromTs(edit.due)} /></Field>
              <Field label="Priority"><select name="priority" defaultValue={edit.priority}><option value={1}>High</option><option value={2}>Normal</option><option value={3}>Low</option></select></Field>
              <Field label="Status"><select name="status" defaultValue={edit.status}><option value="open">Open</option><option value="doing">In progress</option><option value="done">Done</option></select></Field>
            </div>
            <footer><button className="primary" disabled={busy}>Save</button></footer>
          </form>
        </Modal>
      )}
    </Page>
  );
}
