import { Plug, Search, Trash2 } from "lucide-react";
import { useState } from "react";
import { call, type Row, useData } from "../api";
import { DeleteButton, Empty, Field, Modal, Page, Segmented, Status, submit, Text, Toggle, useAction, useApp } from "../ui";
import { label } from "../util";
import Apps from "./Apps";

const PRESETS: Row[] = [
  { name: "browser", about: "Controls a separate browser window: opens pages, clicks and fills in forms.", command: "npx", args: ["-y", "@playwright/mcp@latest", "--isolated"], env: [] },
  { name: "github", about: "Repositories, issues and pull requests. Needs a GitHub access token.", url: "https://api.githubcopilot.com/mcp/", token: true },
  { name: "notion", about: "Pages and databases. Needs an integration token.", command: "npx", args: ["-y", "@notionhq/notion-mcp-server"], env: ["NOTION_TOKEN"] },
];
const plain = (n: string) => n.replace(/^mcp__/, "").replace(/_+/g, " ").replace(/^./, (c) => c.toUpperCase());
type Tab = "tools" | "apps" | "servers" | "plugins" | "skills";

export default function Tools() {
  const [tab, setTab] = useState<Tab>("tools");
  return (
    <Page title="Tools" about="What Velatura can use, and when it must ask you first." actions={<Segmented label="Section" value={tab} onChange={setTab} options={[["tools", "Permissions"], ["apps", "Apps"], ["servers", "MCP servers"], ["plugins", "Plugins"], ["skills", "Skills"]]} />}>
      {tab === "tools" ? <Catalog /> : tab === "apps" ? <Apps /> : tab === "servers" ? <Servers /> : tab === "plugins" ? <Plugins /> : <Skills />}
    </Page>
  );
}

const RISK: Record<string, string> = { read: "Only reads", write: "Changes local data", exec: "Controls the computer", external: "Reaches others", destructive: "Cannot be undone", financial: "Spends money" };

function Catalog() {
  const { state, set } = useApp();
  const { data } = useData<Row[]>("tools", {}, ["tools"]);
  const [q, setQ] = useState("");
  const [run] = useAction();
  const p = state.settings.permissions;
  const rows = data?.filter((t) => `${t.name} ${t.about} ${t.group}`.toLowerCase().includes(q.toLowerCase()));
  return (
    <>
      <div className="search"><Search size={17} /><input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search tools" aria-label="Search tools" /></div>
      <ul className="rows">
        {rows?.map((t) => (
          <li key={t.name} className="row">
            <div className="item"><span><b>{plain(t.name)}</b><small className="muted">{t.about}</small></span><small className="muted">{RISK[t.risk]}</small></div>
            <select aria-label={`Permission for ${plain(t.name)}`} value={p[t.name] ?? ""} onChange={(e) => run(() => { const n = { ...p }; e.target.value ? (n[t.name] = e.target.value) : delete n[t.name]; return set("permissions", n); })}>
              <option value="">Follow autonomy level</option>{t.risk !== "financial" && <option value="allow">Always allow</option>}<option value="ask">Always ask</option><option value="deny">Never</option>
            </select>
          </li>
        ))}
      </ul>
    </>
  );
}

function Servers() {
  const { state, set } = useApp();
  const servers: Row[] = state.settings.mcp_servers;
  const { data: status, reload } = useData<Row>("mcp_status", {}, ["tools"]);
  const [edit, setEdit] = useState<Row>();
  const [run, busy] = useAction();
  const save = (next: Row[]) => set("mcp_servers", next);
  const toggle = (s: Row, on: boolean) => run(async () => {
    await save(servers.map((x) => (x.name === s.name ? { ...x, enabled: on } : x)));
    await call(on ? "mcp_connect" : "mcp_disconnect", { name: s.name });
    reload();
  });
  return (
    <>
      <div className="row"><button onClick={() => setEdit({ args: [], env: [] })}><Plug size={16} /> Add a server</button></div>
      {!servers.length && <Empty title="No servers connected">MCP servers add tools from other apps. A server runs with your user account, so add only ones you trust.</Empty>}
      <ul className="rows">
        {servers.map((s) => (
          <li key={s.name} className="row">
            <button className="item" onClick={() => setEdit(s)}><span><b>{s.name}</b><small className="muted">{s.url || [s.command, ...(s.args ?? [])].join(" ")}</small></span>
              {status?.[s.name] !== undefined ? <Status kind="good">{status[s.name]} tools</Status> : s.enabled ? <Status kind="bad">Not connected</Status> : <Status kind="idle">Off</Status>}</button>
            <Toggle label={`${s.name} on`} disabled={busy} on={!!s.enabled} onChange={(on) => toggle(s, on)} />
            <DeleteButton what="server" onDelete={async () => { await call("mcp_disconnect", { name: s.name }); await save(servers.filter((x) => x.name !== s.name)); }}><Trash2 size={16} /></DeleteButton>
          </li>
        ))}
      </ul>
      <h2>Suggestions</h2>
      <ul className="rows">{PRESETS.filter((p) => !servers.some((s) => s.name === p.name)).map((p) => <li key={p.name} className="row"><div className="item"><span><b>{p.name.replace(/^./, (c: string) => c.toUpperCase())}</b><small className="muted">{p.about}</small></span></div><button onClick={() => setEdit(p)}>Set up</button></li>)}</ul>
      {edit && (
        <Modal title="MCP server" onClose={() => setEdit(undefined)}>
          <form onSubmit={submit((v) => run(async () => {
            const name = (edit.enabled !== undefined ? edit.name : v.name).trim();
            const env = v.env.split("\n").map((l) => l.trim()).filter(Boolean);
            for (const l of env) if (l.includes("=")) await call("secret_set", { name: `mcp:${name}:${l.slice(0, l.indexOf("="))}`, value: l.slice(l.indexOf("=") + 1) });
            if (v.token) await call("secret_set", { name: `mcp:${name}:token`, value: v.token });
            const cfg = { name, url: v.url.trim(), command: v.command.trim(), args: v.args.split("\n").filter((x) => x.trim()), env: env.map((l) => l.split("=")[0]), trusted: v.trusted === "on", enabled: true };
            await save([...servers.filter((x) => x.name !== name), cfg]);
            await call("mcp_connect", { name });
            reload();
            setEdit(undefined);
          }, "Connected."))}>
            <Field label="Name"><input name="name" defaultValue={edit.name} required pattern="[A-Za-z0-9 _\-]+" disabled={edit.enabled !== undefined} /></Field>
            <Field label="Command" hint="For a server that runs on this computer."><input name="command" defaultValue={edit.command} /></Field>
            <Field label="Arguments" hint="One per line."><textarea name="args" rows={3} defaultValue={edit.args?.join("\n")} /></Field>
            <Field label="Environment" hint="One NAME=value per line. Values go to the system keyring and are not shown again."><textarea name="env" rows={2} defaultValue={edit.env?.join("\n")} /></Field>
            <Field label="Address" hint="For a remote server, instead of a command."><input name="url" type="url" defaultValue={edit.url} /></Field>
            <Field label="Access token" hint="Only for a remote server. Stored in the system keyring."><input name="token" type="password" autoComplete="off" /></Field>
            <label className="row"><input type="checkbox" className="check" name="trusted" defaultChecked={edit.trusted} /> I trust this server: run tools it marks as read-only without asking</label>
            <footer><button className="primary" disabled={busy}>{busy ? "Connecting" : "Save and connect"}</button></footer>
          </form>
        </Modal>
      )}
    </>
  );
}

function Plugins() {
  const { state, ask } = useApp();
  const { data } = useData<Row[]>("plugins", {}, ["tools"]);
  const [run] = useAction();
  const [wish, setWish] = useState("");
  return (
    <>
      <form className="search" onSubmit={(e) => { e.preventDefault(); if (wish.trim()) ask(`Create a new tool with plugin_create: ${wish}. Test it, then show me how to use it.`); }}><Plug size={17} /><input value={wish} onChange={(e) => setWish(e.target.value)} placeholder="Describe a tool and Velatura writes, tests and installs it" aria-label="Describe a new tool" /></form>
      {!state.sandbox && <p className="error">Plugins need the bubblewrap package, which isolates them from your files.</p>}
      {data && !data.length && <Empty title="No plugins yet">Plugins are small scripts that run in a sandbox. If one is changed outside the app, it is switched off.</Empty>}
      <ul className="rows">{data?.map((p) => <li key={p.name} className="row"><div className="item"><span><b>{label(p.name)}</b><small className="muted">{p.error ?? p.about}{p.network && ". Uses the internet."}</small></span></div><Toggle label={`${p.name} on`} on={p.enabled} disabled={!!p.error} onChange={(on) => run(() => call("plugin_enable", { name: p.name, on }))} /></li>)}</ul>
    </>
  );
}

function Skills() {
  const { data } = useData<Row[]>("skills", {}, ["tools"]);
  const [open, setOpen] = useState<string>();
  const { data: text } = useData<string>(open ? "skill_read" : null, { name: open });
  return (
    <>
      <p className="muted">Written instructions that Velatura reads before a kind of work. Ask it to save a new one after it has learned something.</p>
      <ul className="rows">{data?.map((s) => <li key={s.name}><button className="item" onClick={() => setOpen(s.name)}><span><b>{label(s.name.replace(/-/g, " "))}</b><small className="muted">{s.description}</small></span></button></li>)}</ul>
      {open && text && <Modal title={label(open.replace(/-/g, " "))} onClose={() => setOpen(undefined)} wide><Text>{text.replace(/^---[\s\S]*?---\n/, "")}</Text></Modal>}
    </>
  );
}
