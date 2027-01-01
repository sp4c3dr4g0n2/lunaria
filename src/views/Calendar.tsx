import { ChevronLeft, ChevronRight, Trash2 } from "lucide-react";
import { useState } from "react";
import { call, type Row, useData } from "../api";
import { DeleteButton, Field, Modal, Page, remove, submit, useAction } from "../ui";
import { lang } from "../t";
import { fromTs, local, sameDay, weeks, when } from "../util";

export default function Calendar() {
  const [month, setMonth] = useState(() => new Date(new Date().getFullYear(), new Date().getMonth(), 1));
  const [day, setDay] = useState(new Date());
  const [edit, setEdit] = useState<Row>();
  const [run, busy] = useAction();
  const grid = weeks(month);
  const first = grid[0][0], last = grid.at(-1)![6];
  const { data, error } = useData<Row[]>("events", { from: +first / 1000, to: +new Date(last.getFullYear(), last.getMonth(), last.getDate() + 1) / 1000 }, ["events"]);
  const { data: tasks } = useData<Row[]>("tasks", {}, ["tasks"]);
  // An event that spans several days shows on each of them.
  const on = (d: Date) => (data ?? []).filter((e) => e.starts * 1000 < +new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1) && Math.max(e.ends, e.starts + 1) * 1000 > +new Date(d.getFullYear(), d.getMonth(), d.getDate()));
  const due = (d: Date) => (tasks ?? []).filter((t) => t.due && t.status !== "done" && sameDay(new Date(t.due * 1000), d));
  const move = (n: number) => setMonth(new Date(month.getFullYear(), month.getMonth() + n, 1));
  const create = (d: Date) => setEdit({ starts: +new Date(d.getFullYear(), d.getMonth(), d.getDate(), Math.min(new Date().getHours() + 1, 23)) / 1000 });
  const hm = (ts: number) => local(new Date(ts * 1000)).slice(11);

  return (
    <Page wide title={month.toLocaleDateString(lang, { month: "long", year: "numeric" })} actions={
      <>
        <button className="icon" aria-label="Previous month" onClick={() => move(-1)}><ChevronLeft size={18} /></button>
        <button onClick={() => { const n = new Date(); setMonth(new Date(n.getFullYear(), n.getMonth(), 1)); setDay(n); }}>Today</button>
        <button className="icon" aria-label="Next month" onClick={() => move(1)}><ChevronRight size={18} /></button>
        <button className="primary" onClick={() => create(day)}>New event</button>
      </>}>
      {error && <p className="error">{error}</p>}
      <div className="calendar">
        <div className="month" role="group" aria-label="Month">
          {grid[0].map((d) => <div key={d.getDay()} className="dow muted">{d.toLocaleDateString(lang, { weekday: "short" })}</div>)}
          {grid.flat().map((d) => {
            const ev = on(d);
            const extra = ev.length - 2 + (due(d).length ? 1 : 0);
            return (
              <button key={+d} aria-pressed={sameDay(d, day)} aria-label={`${d.toLocaleDateString(lang, { dateStyle: "full" })}, ${ev.length} events`} className={`day${d.getMonth() !== month.getMonth() ? " other" : ""}${sameDay(d, new Date()) ? " today" : ""}`} onClick={() => setDay(d)} onDoubleClick={() => create(d)}>
                <b>{d.getDate()}</b>
                {ev.slice(0, 2).map((e) => <span key={e.id}>{e.title}</span>)}
                {extra > 0 && <small className="muted">{ev.length > 2 ? `${ev.length - 2} more` : `${due(d).length} due`}</small>}
              </button>
            );
          })}
        </div>
        <aside className="card">
          <h2>{day.toLocaleDateString(lang, { weekday: "long", day: "numeric", month: "long" })}</h2>
          {!on(day).length && !due(day).length && <p className="muted">Nothing planned.</p>}
          <ul className="plain">
            {on(day).map((e) => (
              <li key={e.id} className="row">
                <button className="item" onClick={() => setEdit(e)}><span><b>{e.title}</b><small className="muted">{sameDay(new Date(e.starts * 1000), new Date(e.ends * 1000)) ? `${hm(e.starts)} to ${hm(e.ends)}` : `${when(e.starts)} to ${when(e.ends)}`}{e.location && `, ${e.location}`}</small></span></button>
                <DeleteButton what="event" onDelete={() => remove("events", e.id)}><Trash2 size={16} /></DeleteButton>
              </li>
            ))}
            {due(day).map((t) => <li key={`t${t.id}`} className="item"><span>{t.title}<small className="muted">Task due {hm(t.due)}</small></span></li>)}
          </ul>
        </aside>
      </div>
      {edit && (
        <Modal title={edit.id ? "Event" : "New event"} onClose={() => setEdit(undefined)}>
          <form onSubmit={submit((v) => run(() => call("event_save", { ...v, remind_min: +v.remind_min, ...(edit.id ? { id: edit.id } : {}) })).then((r) => r && setEdit(undefined)))}>
            <Field label="Title"><input name="title" defaultValue={edit.title} required autoFocus /></Field>
            <div className="grid2">
              <Field label="Starts"><input name="starts" type="datetime-local" defaultValue={fromTs(edit.starts)} required /></Field>
              <Field label="Ends"><input name="ends" type="datetime-local" defaultValue={fromTs(edit.ends ?? edit.starts + 3600)} required /></Field>
            </div>
            <Field label="Place"><input name="location" defaultValue={edit.location} /></Field>
            <Field label="Notes"><textarea name="notes" rows={3} defaultValue={edit.notes} /></Field>
            <Field label="Remind me (minutes before)"><input name="remind_min" type="number" min={0} defaultValue={edit.remind_min ?? 15} /></Field>
            <footer><button className="primary" disabled={busy}>Save</button></footer>
          </form>
        </Modal>
      )}
    </Page>
  );
}
