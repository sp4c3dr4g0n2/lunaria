import { ChartNoAxesCombined, GripVertical, Pencil, Plus, Sparkles, Table2, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import ReactGridLayout, { useContainerWidth } from "react-grid-layout";
import { Area, AreaChart, Bar, BarChart, CartesianGrid, Cell, Legend, Line, LineChart, Pie, PieChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { call, type Row, useData } from "../api";
import { DeleteButton, Empty, Field, Modal, Page, remove, Segmented, submit, Text, useAction, useApp } from "../ui";
import { number, when } from "../util";

const TYPES: Record<string, string> = { kpi: "Big number", line: "Line chart", area: "Area chart", bar: "Bar chart", pie: "Share chart", table: "Table", list: "List", timeline: "Timeline", text: "Text" };
const SOURCES: Record<string, string> = { kpi: "Business KPIs", usage: "Assistant usage", static: "Figures I type", tasks: "Tasks", milestones: "Milestones", events: "Calendar", messages: "Messages", facts: "Business findings" };
const CHARTS = ["kpi", "line", "area", "bar", "pie"];
const MAX_SERIES = 8;

export default function Dashboards() {
  const { arg } = useApp();
  const { data, error } = useData<Row[]>("dashboards", {}, ["dashboards"]);
  const { data: businesses } = useData<Row[]>("businesses", {}, ["businesses"]);
  const [id, setId] = useState<number | undefined>(arg);
  const [add, setAdd] = useState(false);
  const [run, busy] = useAction();
  const { toast } = useApp();
  const current = data?.find((d) => d.id === id) ?? data?.[0];
  const create = submit((v) => run(async () => {
    const business_id = v.business ? +v.business : undefined;
    if (v.wish.trim()) {
      await call("background", { title: `Dashboard: ${v.name}`, text: `Create a dashboard named "${v.name}"${business_id ? ` for business ${business_id}` : ""}. Read dashboard_schema first. What it should show: ${v.wish}` });
      toast("Velatura is building it. It appears here when ready.");
    } else {
      await call("dashboard_save", { name: v.name, business_id, widgets: [] });
    }
    setAdd(false);
  }));
  return (
    <Page wide title={current?.name ?? "Dashboards"} actions={
      <>
        {data && data.length > 1 && <select aria-label="Dashboard" value={current?.id} onChange={(e) => setId(+e.target.value)}>{data.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</select>}
        <button onClick={() => setAdd(true)}><Plus size={16} /> New dashboard</button>
      </>}>
      {error && <p className="error">{error}</p>}
      {data && !data.length && <Empty icon={<ChartNoAxesCombined size={28} />} title="No dashboards yet"><p>Describe what you want to see and Velatura builds it, or add widgets yourself.</p><button className="primary" onClick={() => setAdd(true)}>New dashboard</button></Empty>}
      {current && <Board key={current.id} id={current.id} />}
      {add && (
        <Modal title="New dashboard" onClose={() => setAdd(false)}>
          <form onSubmit={create}>
            <Field label="Name"><input name="name" required autoFocus /></Field>
            <Field label="Business"><select name="business"><option value="">None</option>{businesses?.map((b) => <option key={b.id} value={b.id}>{b.name}</option>)}</select></Field>
            <Field label="What should it show? (optional)" hint="Leave empty to start with a blank board."><textarea name="wish" rows={3} /></Field>
            <footer><button className="primary" disabled={busy}>Create</button></footer>
          </form>
        </Modal>
      )}
    </Page>
  );
}

function Board({ id }: { id: number }) {
  const { toast } = useApp();
  const { data: board, error } = useData<Row>("dashboard", { id }, ["dashboards"]);
  const [days, setDays] = useState(0);
  const [edit, setEdit] = useState<Row>();
  const [wish, setWish] = useState("");
  const [run, busy] = useAction();
  if (!board) return error ? <p className="error">{error}</p> : null;
  const save = (widgets: Row[]) => run(() => call("dashboard_save", { id, name: board.name, widgets }));
  const moved = (layout: readonly any[]) => {
    const next = board.widgets.map((w: Row) => { const l = layout.find((x) => x.i === w.id); return l ? { ...w, x: l.x, y: l.y, w: l.w, h: l.h } : w; });
    if (JSON.stringify(next) !== JSON.stringify(board.widgets)) save(next);
  };
  return (
    <>
      <div className="board-bar">
        <form className="search" onSubmit={(e) => { e.preventDefault(); if (!wish.trim()) return; run(() => call("background", { title: `Dashboard: ${board.name}`, text: `Change dashboard ${id} ("${board.name}"). Read dashboard_schema and dashboard_get ${id} first, keep the widgets I did not mention, then save the complete list. Requested change: ${wish}` }), "Velatura is changing the dashboard.").then(() => setWish("")); }}>
          <Sparkles size={17} /><input value={wish} onChange={(e) => setWish(e.target.value)} placeholder="Describe a change, for example: show revenue as bars and add my open tasks" aria-label="Describe a change to this dashboard" />
        </form>
        <Segmented label="Period" value={days} onChange={setDays} options={[[7, "7 days"], [30, "30 days"], [90, "90 days"], [0, "All"]]} />
        <button onClick={() => setEdit({ type: "kpi", source: { type: "kpi" } })}><Plus size={16} /> Widget</button>
        <DeleteButton what="dashboard" onDelete={() => remove("dashboards", id).then(() => toast("Dashboard deleted."))}><Trash2 size={16} /></DeleteButton>
      </div>
      {!board.widgets.length && <Empty title="This dashboard is empty">Add a widget or describe what you want above.</Empty>}
      <Grid widgets={board.widgets} onMove={moved}>
        {board.widgets.map((w: Row) => (
          <section key={w.id} className="widget card" aria-label={w.title || TYPES[w.type]}>
            <Widget w={w} business={board.business_id} days={days} busy={busy} onEdit={() => setEdit(w)} onDelete={() => save(board.widgets.filter((x: Row) => x.id !== w.id))} />
          </section>
        ))}
      </Grid>
      {edit && <WidgetForm w={edit} onClose={() => setEdit(undefined)} onSave={(w) => save(w.id ? board.widgets.map((x: Row) => (x.id === w.id ? w : x)) : [...board.widgets, w]).then((r) => r && setEdit(undefined))} />}
    </>
  );
}

// Its own component, because the width hook measures only what exists when it first mounts.
function Grid({ widgets, onMove, children }: { widgets: Row[]; onMove: (l: readonly any[]) => void; children: React.ReactNode }) {
  const { width, containerRef, mounted } = useContainerWidth();
  const narrow = width < 640;
  return (
    <div ref={containerRef as any}>
      {mounted && (
        <ReactGridLayout key={String(narrow)} width={width} gridConfig={{ cols: narrow ? 1 : 12, rowHeight: 28, margin: [14, 14], containerPadding: [0, 0] } as any} dragConfig={{ enabled: !narrow, handle: ".grip" } as any} resizeConfig={{ enabled: !narrow } as any}
          layout={widgets.map((w, i) => (narrow ? { i: w.id, x: 0, y: i * 50, w: 1, h: w.h } : { i: w.id, x: w.x, y: w.y, w: w.w, h: w.h, minW: 2, minH: 3 }))}
          onDragStop={(l: any) => onMove(l)} onResizeStop={(l: any) => onMove(l)}>
          {children as any}
        </ReactGridLayout>
      )}
    </div>
  );
}

/** Every numeric column except the label, in a stable order. */
export function series(rows: Row[]): string[] {
  const s = new Set<string>();
  rows.forEach((r) => Object.keys(r).forEach((k) => k !== "label" && typeof r[k] === "number" && s.add(k)));
  return [...s];
}

function Widget({ w, business, days, onEdit, onDelete, busy }: { w: Row; business?: number; days: number; onEdit: () => void; onDelete: () => void; busy: boolean }) {
  const { data, error } = useData<Row>(w.type === "text" ? null : "widget_data", { source: w.source, business_id: business, days }, ["businesses", "tasks", "milestones", "facts", "events", "comms", "run"]);
  const [table, setTable] = useState(false);
  const rows: Row[] = data?.rows ?? [];
  const chart = ["line", "area", "bar", "pie"].includes(w.type);
  return (
    <>
      <header>
        <span className="grip" title="Drag to move"><GripVertical size={15} /></span><h3>{w.title || TYPES[w.type]}</h3>
        {chart && <button className="icon" aria-pressed={table} aria-label="Show as table" title="Show as table" onClick={() => setTable(!table)}><Table2 size={15} /></button>}
        <button className="icon" aria-label="Edit widget" title="Edit" onClick={onEdit}><Pencil size={14} /></button>
        <button className="icon" aria-label="Remove widget" title="Remove" disabled={busy} onClick={onDelete}><Trash2 size={14} /></button>
      </header>
      <div className="widget-body">
        {error ? <p className="error">{error}</p> : w.type === "text" ? <Text>{w.text}</Text> : !data ? null : !rows.length ? <p className="muted nodata">No data yet.</p>
          : w.type === "kpi" ? <Kpi rows={rows} meta={data.meta} /> : chart && !table ? <Chart type={w.type} rows={rows} /> : <Rows rows={rows} type={chart ? "table" : w.type} />}
      </div>
      {data?.estimated && <small className="muted note">Includes estimates</small>}
    </>
  );
}

function Kpi({ rows, meta }: { rows: Row[]; meta?: Row }) {
  const key = series(rows)[0];
  const have = rows.filter((r) => typeof r[key] === "number");
  const last = have.at(-1), prev = have.at(-2);
  if (!last) return <p className="muted nodata">No data yet.</p>;
  const m = meta?.[key];
  const diff = prev ? last[key] - prev[key] : null;
  return (
    <div className="kpi">
      <strong>{number(last[key])}{m?.unit && <small> {m.unit}</small>}</strong>
      <span className="muted">{key}, {last.label}{m?.target != null && `. Target ${number(m.target)}`}</span>
      {diff !== null && diff !== 0 && <span className="muted">{diff > 0 ? "Up" : "Down"} {number(Math.abs(diff))} since {prev!.label}</span>}
    </div>
  );
}

function Chart({ type, rows }: { type: string; rows: Row[] }) {
  const all = series(rows);
  const keys = all.slice(0, MAX_SERIES);
  const color = (i: number) => `var(--s${i + 1})`;
  if (!keys.length) return <p className="muted nodata">There are no figures to draw.</p>;
  const common = { data: rows, margin: { top: 8, right: 14, left: 0, bottom: 0 } };
  const axis = { stroke: "var(--ink-2)", tickLine: false, axisLine: false, fontSize: 12 };
  const frame = [
    <CartesianGrid key="g" stroke="var(--hair)" vertical={false} />, <XAxis key="x" dataKey="label" {...axis} minTickGap={28} />, <YAxis key="y" {...axis} width={52} tickFormatter={number} />,
    <Tooltip key="t" content={<Tip />} cursor={type === "bar" ? { fill: "var(--hover)" } : { stroke: "var(--ink-2)", strokeWidth: 1 }} />,
    ...(keys.length > 1 ? [<Legend key="l" iconType="circle" iconSize={8} formatter={(v) => <span style={{ color: "var(--ink)" }}>{v}</span>} />] : []),
  ];
  // Estimates are dashed, so they never pass for measured values.
  const dash = (k: string) => (k.endsWith("(estimate)") ? "6 4" : undefined);
  const pie = rows.map((r) => ({ name: String(r.label), value: Math.max(0, r[keys[0]] ?? 0) }));
  const shares = pie.length > MAX_SERIES ? [...pie.slice(0, MAX_SERIES - 1), { name: "Other", value: pie.slice(MAX_SERIES - 1).reduce((n, p) => n + p.value, 0) }] : pie;
  return (
    <>
      <ResponsiveContainer width="100%" height="100%">
        {type === "line" ? <LineChart {...common}>{frame}{keys.map((k, i) => <Line key={k} dataKey={k} stroke={color(i)} strokeWidth={2} strokeDasharray={dash(k)} dot={rows.length < 13 ? { r: 4, fill: color(i), stroke: "var(--card)", strokeWidth: 2, strokeDasharray: "" } : false} activeDot={{ r: 5 }} connectNulls isAnimationActive={false} />)}</LineChart>
          : type === "area" ? <AreaChart {...common}>{frame}{keys.map((k, i) => <Area key={k} dataKey={k} stroke={color(i)} strokeWidth={2} strokeDasharray={dash(k)} fill={color(i)} fillOpacity={0.1} connectNulls isAnimationActive={false} />)}</AreaChart>
          : type === "bar" ? <BarChart {...common} barGap={2}>{frame}{keys.map((k, i) => <Bar key={k} dataKey={k} fill={color(i)} fillOpacity={dash(k) ? 0.5 : 1} maxBarSize={24} radius={[4, 4, 0, 0]} isAnimationActive={false} />)}</BarChart>
          : <PieChart><Pie data={shares} dataKey="value" nameKey="name" innerRadius="55%" outerRadius="85%" stroke="var(--card)" strokeWidth={2} isAnimationActive={false}>{shares.map((_, i) => <Cell key={i} fill={color(i)} />)}</Pie><Tooltip content={<Tip />} /><Legend iconType="circle" iconSize={8} formatter={(v, e: any) => <span style={{ color: "var(--ink)" }}>{v} {number(e?.payload?.value)}</span>} /></PieChart>}
      </ResponsiveContainer>
      {all.length > MAX_SERIES && <small className="muted note">Showing {MAX_SERIES} of {all.length} series. The table has all of them.</small>}
    </>
  );
}

function Tip({ active, payload, label }: any) {
  if (!active || !payload?.length) return null;
  return <div className="tip">{label !== undefined && <b>{label}</b>}{payload.map((p: any) => <div key={p.name}><i style={{ background: p.color ?? p.payload?.fill }} />{p.name}<span className="num">{number(p.value)}</span></div>)}</div>;
}

function Rows({ rows, type }: { rows: Row[]; type: string }) {
  const show = (k: string, v: any) => (k === "time" ? when(v) : typeof v === "number" ? number(v) : (v ?? ""));
  if (type !== "table") return (
    <ul className={type === "timeline" ? "timeline" : "plain"}>
      {rows.map((r, i) => <li key={i} className={r.status === "done" ? "done" : ""}><span>{r.label}</span><time>{r.date ?? when(r.time)}</time></li>)}
    </ul>
  );
  const cols = ["label", ...new Set(rows.flatMap((r) => Object.keys(r).filter((k) => k !== "label")))];
  return (
    <table>
      <thead><tr>{cols.map((c) => <th key={c}>{c === "label" ? "" : c.replace(/^./, (x) => x.toUpperCase())}</th>)}</tr></thead>
      <tbody>{rows.map((r, i) => <tr key={i}>{cols.map((c) => <td key={c} className={typeof r[c] === "number" && c !== "time" ? "num" : ""}>{show(c, r[c])}</td>)}</tr>)}</tbody>
    </table>
  );
}

/** "Jan, 10" lines after a "Month, Sales" heading, as rows of figures. */
export function typed(text: string): Row[] {
  const [head, ...lines] = text.trim().split("\n").map((l) => l.split(/[,;\t]/).map((c) => c.trim()));
  if (!head || head.length < 2 || !lines.length) throw new Error("Write a heading line and at least one line of figures.");
  return lines.map((l, n) => Object.fromEntries([["label", l[0]], ...head.slice(1).map((h, i) => {
    const v = Number(l[i + 1]);
    if (!l[i + 1] || Number.isNaN(v)) throw new Error(`Line ${n + 2}: "${l[i + 1] ?? ""}" is not a number. Use a point for decimals.`);
    return [h, v];
  })]));
}

function WidgetForm({ w, onClose, onSave }: { w: Row; onClose: () => void; onSave: (w: Row) => void }) {
  const { toast } = useApp();
  const [type, setType] = useState<string>(w.type);
  const [source, setSource] = useState<string>(w.source?.type ?? "kpi");
  const allowed = Object.keys(SOURCES).filter((s) => !CHARTS.includes(type) || ["kpi", "usage", "static"].includes(s));
  useEffect(() => { if (!allowed.includes(source)) setSource(allowed[0]); }, [type]);
  const old: Row[] = w.source?.rows ?? [];
  const cols = series(old);
  const text = old.length ? [["Label", ...cols].join(", "), ...old.map((r) => [r.label, ...cols.map((c) => r[c])].join(", "))].join("\n") : "Month, Sales\nJan, 10\nFeb, 14";
  return (
    <Modal title={w.id ? "Edit widget" : "Add a widget"} onClose={onClose}>
      <form onSubmit={submit((v) => {
        try {
          const names = v.names?.split(",").map((x) => x.trim()).filter(Boolean);
          const src = type === "text" ? undefined : source === "static" ? { type: source, rows: typed(v.rows) } : { ...(w.source?.type === source ? w.source : {}), type: source, ...(source === "kpi" ? { names } : {}) };
          onSave({ ...w, type, title: v.title, text: v.text ?? "", source: src });
        } catch (e) { toast((e as Error).message, true); }
      })}>
        <div className="grid2">
          <Field label="Show as"><select value={type} onChange={(e) => setType(e.target.value)}>{Object.entries(TYPES).map(([k, v]) => <option key={k} value={k}>{v}</option>)}</select></Field>
          {type !== "text" && <Field label="Data"><select value={source} onChange={(e) => setSource(e.target.value)}>{allowed.map((s) => <option key={s} value={s}>{SOURCES[s]}</option>)}</select></Field>}
        </div>
        <Field label="Title"><input name="title" defaultValue={w.title} /></Field>
        {type === "text" && <Field label="Text"><textarea name="text" rows={6} defaultValue={w.text} /></Field>}
        {type !== "text" && source === "kpi" && <Field label="KPI names" hint="Separate with commas. Leave empty for all."><input name="names" defaultValue={w.source?.names?.join(", ")} /></Field>}
        {type !== "text" && source === "static" && <Field label="Figures" hint="One line per row, separated by commas."><textarea name="rows" rows={6} defaultValue={text} /></Field>}
        <footer><button className="primary">Save</button></footer>
      </form>
    </Modal>
  );
}
