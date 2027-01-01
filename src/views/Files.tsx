import { ArrowUp, Database, ExternalLink, File, Folder, FolderPlus, RefreshCw, Search, Trash2 } from "lucide-react";
import { useState } from "react";
import { call, type Row, useData } from "../api";
import { Empty, Field, Modal, Page, submit, Text, useAction, useApp } from "../ui";
import { size, when } from "../util";

const TEXT = /\.(md|txt|csv|json|ya?ml|toml|html?|css|jsx?|tsx?|py|rs|sh|log|xml|ini|sql|svg)$/i;

export default function Files() {
  const { state, arg, set, toast } = useApp();
  const [path, setPath] = useState<string>(arg ?? state.workspace);
  const { data, error, reload } = useData<Row>("files", { path }, ["files"]);
  const { data: docs, reload: reloadDocs } = useData<Row[]>("docs");
  const [open, setOpen] = useState<Row>();
  const [query, setQuery] = useState("");
  const [asking, setAsking] = useState(false);
  const [hits, setHits] = useState<Row[]>();
  const [run, busy] = useAction();
  const indexed = new Set(docs?.map((d) => d.path));

  const look = (f: Row) => f.dir ? setPath(f.path) : TEXT.test(f.name) || /\.pdf$/i.test(f.name) ? setOpen(f) : void run(() => call("file_open", { path: f.path }));
  const index = (p: string) => run(async () => {
    const r = await call("file_index", { path: p });
    await reloadDocs();
    toast(`${r.indexed ?? 0} files indexed, ${r.unchanged ?? 0} unchanged, ${r.skipped ?? 0} skipped.`);
  });
  const share = (folder: string) => run(async () => { await set("file_roots", [...new Set([...state.settings.file_roots, folder])]); setPath(folder); setAsking(false); });
  const addFolder = async () => {
    if (!("__TAURI_INTERNALS__" in window)) return setAsking(true);
    const picked = await (await import("@tauri-apps/api/core")).invoke<string | null>("plugin:dialog|open", { options: { directory: true } });
    if (typeof picked === "string") await share(picked);
  };

  return (
    <Page title="Files" about="Your workspace and the folders you share with Lunaria." actions={<><button onClick={addFolder}><FolderPlus size={16} /> Share a folder</button><button disabled={busy} onClick={() => index(path)}><Database size={16} /> Index this folder</button></>}>
      {asking && (
        <Modal title="Share a folder" onClose={() => setAsking(false)}>
          <form onSubmit={submit((v) => share(v.path.trim()))}>
            <Field label="Folder path" hint="A folder on the computer."><input name="path" required defaultValue={state.home} /></Field>
            <footer><button className="primary" disabled={busy}>Share</button></footer>
          </form>
        </Modal>
      )}
      <form className="search" role="search" onSubmit={(e) => { e.preventDefault(); if (query.trim()) run(() => call("knowledge_search", { query })).then((h) => h && setHits(h)); else setHits(undefined); }}>
        <Search size={16} /><input value={query} onChange={(e) => (setQuery(e.target.value), e.target.value || setHits(undefined))} placeholder="Search inside indexed files" aria-label="Search inside indexed files" />
      </form>
      {hits ? (
        <ul className="rows">
          {!hits.length && <Empty title="Nothing found">{docs?.length ? "Try other words." : "Index a folder first."}</Empty>}
          {hits.map((h, i) => <li key={i}><button className="item" onClick={() => look({ path: h.path, name: h.path.split("/").pop() })}><span><b>{h.path.split("/").pop()}</b><small className="muted clamp">{h.text}</small></span></button></li>)}
        </ul>
      ) : (
        <>
          <div className="pathbar">
            <button className="icon" aria-label="Parent folder" disabled={!data?.parent} onClick={() => setPath(data!.parent)}><ArrowUp size={16} /></button>
            <span title={data?.path}>{data?.path ?? path}</span>
            <button className="icon" aria-label="Reload" onClick={reload}><RefreshCw size={16} /></button>
            <select aria-label="Shared folders" value="" onChange={(e) => e.target.value && setPath(e.target.value)}>
              <option value="">Go to</option>
              {[state.workspace, ...state.settings.file_roots].map((r: string) => <option key={r} value={r}>{r.split("/").pop()}</option>)}
            </select>
          </div>
          {error && <p className="error">{error}</p>}
          {data && !data.items.length && <Empty icon={<Folder size={28} />} title="This folder is empty">Files that Lunaria creates for you appear here.</Empty>}
          <ul className="rows">
            {data?.items.filter((f: Row) => !f.name.startsWith(".")).map((f: Row) => (
              <li key={f.path} className="row">
                <button className="item" onClick={() => look(f)}>
                  {f.dir ? <Folder size={18} className="tint" /> : <File size={18} />}
                  <span><b>{f.name}</b></span>
                  {indexed.has(f.path) && <small className="muted">Indexed</small>}
                  <small className="muted num">{f.dir ? "" : size(f.size)}</small><time>{when(f.modified)}</time>
                </button>
                <button className="icon" aria-label={`Move ${f.name} to Lunaria's trash`} title="Move to Lunaria's trash" onClick={() => run(() => call("file_delete", { path: f.path }), "Moved to Lunaria's trash.").then(reload)}><Trash2 size={16} /></button>
              </li>
            ))}
          </ul>
        </>
      )}
      {open && <Viewer file={open} onClose={() => setOpen(undefined)} />}
    </Page>
  );
}

function Viewer({ file, onClose }: { file: Row; onClose: () => void }) {
  const { data, error } = useData<string>("file_read", { path: file.path });
  const [text, setText] = useState<string>();
  const [run, busy] = useAction();
  const md = /\.md$/i.test(file.name);
  const [edit, setEdit] = useState(false);
  const canEdit = !/\.pdf$/i.test(file.name);
  return (
    <Modal title={file.name} onClose={onClose} wide>
      {error && <p className="error">{error}</p>}
      {data !== undefined && (edit ? <textarea className="editor" aria-label="File content" value={text ?? data} onChange={(e) => setText(e.target.value)} spellCheck={false} /> : md ? <Text>{text ?? data}</Text> : <pre className="viewer">{text ?? data}</pre>)}
      <footer>
        <button onClick={() => run(() => call("file_open", { path: file.path }))}><ExternalLink size={16} /> Open in its app</button>
        {canEdit && !edit && <button onClick={() => setEdit(true)}>Edit</button>}
        {edit && <button className="primary" disabled={busy || text === undefined} onClick={() => run(() => call("file_write", { path: file.path, content: text }), "Saved. The previous version is kept.").then(() => setEdit(false))}>Save</button>}
      </footer>
    </Modal>
  );
}
