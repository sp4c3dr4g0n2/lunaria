import { Brain, Plus, Search, Trash2 } from "lucide-react";
import { useState } from "react";
import { call, type Row, useData } from "../api";
import { DeleteButton, Empty, Page, remove, useAction } from "../ui";
import { when } from "../util";

export default function Memory() {
  const [query, setQuery] = useState("");
  const { data, error } = useData<Row[]>("memories", { query }, ["memories"]);
  const [text, setText] = useState("");
  const [kind, setKind] = useState("fact");
  const [run, busy] = useAction();
  return (
    <Page title="Memory" about="What Velatura remembers about you and your work. It is stored only on this computer.">
      <form className="search" onSubmit={(e) => { e.preventDefault(); if (text.trim()) run(() => call("memory_save", { content: text, kind }), "Remembered.").then((r) => r && setText("")); }}>
        <Plus size={17} /><input value={text} onChange={(e) => setText(e.target.value)} placeholder="Teach Velatura something" aria-label="New memory" disabled={busy} />
        <select aria-label="Kind" value={kind} onChange={(e) => setKind(e.target.value)}>{["fact", "preference", "decision", "person"].map((k) => <option key={k} value={k}>{k.replace(/^./, (c) => c.toUpperCase())}</option>)}</select>
      </form>
      <div className="search"><Search size={17} /><input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search memories" aria-label="Search memories" /></div>
      {error && <p className="error">{error}</p>}
      {data && !data.length && <Empty icon={<Brain size={28} />} title={query ? "Nothing found" : "No memories yet"}>{!query && "Velatura saves lasting facts and preferences as you talk."}</Empty>}
      <ul className="rows">
        {data?.map((m) => (
          <li key={m.id} className="row">
            <div className="item"><span>{m.content}<small className="muted">{m.kind.replace(/^./, (c: string) => c.toUpperCase())}{m.source && `, ${m.source}`}</small></span><time>{when(m.created)}</time></div>
            <DeleteButton what="memory" onDelete={() => remove("memories", m.id)}><Trash2 size={16} /></DeleteButton>
          </li>
        ))}
      </ul>
    </Page>
  );
}
