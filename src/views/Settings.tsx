import { Fragment, useEffect, useRef, useState } from "react";
import { call, type Row, useData } from "../api";
import { Field, Line, Modal, Page, Segmented, Status, submit, Toggle, useAction, useApp } from "../ui";
import { number, when } from "../util";
import { Blur } from "./BlackBox";
import { KeyFinder } from "./KeyFinder";

const SECTIONS: [string, string][] = [["general", "General"], ["models", "Models"], ["safety", "Safety"], ["channels", "Channels"], ["voice", "Voice"], ["advanced", "Advanced"], ["log", "Activity log"]];

export default function Settings() {
  const { arg } = useApp();
  const [tab, setTab] = useState<string>(arg ?? "general");
  useEffect(() => { if (arg) setTab(arg); }, [arg]);
  const Tab = { general: General, models: Models, safety: Safety, channels: Channels, voice: Voice, advanced: Advanced, log: Log }[tab]!;
  return (
    <Page title="Settings">
      <Segmented label="Section" value={tab} onChange={setTab} options={SECTIONS} />
      <Tab />
    </Page>
  );
}

function useSecrets(names: string[]) {
  const { data, reload } = useData<Row>("secrets", { names });
  return [data ?? {}, reload] as const;
}

/** A password field that never shows the stored value. */
export function Secret({ name, label, onSaved }: { name: string; label: string; onSaved?: () => void }) {
  const [has, reload] = useSecrets([name]);
  const [run, busy] = useAction();
  const [v, setV] = useState("");
  const save = (value: string, done: string) => run(async () => { await call("secret_set", { name, value }); await reload(); setV(""); onSaved?.(); }, done);
  return (
    <form className="row" onSubmit={(e) => (e.preventDefault(), v.trim() && save(v, "Stored in the system keyring."))}>
      <input type="password" autoComplete="off" value={v} aria-label={label} placeholder={has[name] ? "Stored" : label} onChange={(e) => setV(e.target.value)} />
      {v.trim() ? <button className="primary" disabled={busy}>Save</button> : has[name] && <button type="button" disabled={busy} onClick={() => save("", "Removed.")}>Remove</button>}
    </form>
  );
}

function General() {
  const { state, set } = useApp();
  const s = state.settings;
  const [run] = useAction();
  return (
    <div className="card">
      <Line title="Appearance"><Segmented label="Appearance" value={s.theme} onChange={(v) => run(() => set("theme", v))} options={[["system", "System"], ["light", "Light"], ["dark", "Dark"]]} /></Line>
      <Line title="Your name"><Blur label="Your name" value={s.user_name} onSave={(v) => run(() => set("user_name", v.trim()))} /></Line>
      <Line title="Language" about="For the app and for the answers."><Segmented label="Language" value={/^it/i.test(s.language) ? "it" : s.language ? "en" : ""} onChange={(v) => run(() => set("language", v))} options={[["", "Same as system"], ["it", "Italiano"], ["en", "English"]]} /></Line>
      <Line title="Keep working when the window is closed" about="Automations and message checks continue. Quit from the tray icon."><Toggle label="Keep working when the window is closed" on={s.background !== false} onChange={(v) => run(() => set("background", v))} /></Line>
      <Line title="Workspace" about={state.workspace}><button onClick={() => run(() => call("file_open", { path: state.workspace }))}>Open</button></Line>
      <Line title="Shared folders" about={s.file_roots.length ? undefined : "None. Add one on the Files page."}><div className="stack">{s.file_roots.map((r: string) => <span key={r} className="row"><small>{r}</small><button onClick={() => run(() => set("file_roots", s.file_roots.filter((x: string) => x !== r)))}>Stop sharing</button></span>)}</div></Line>
      {state.restart_pending && <Line title="A new version is ready" about="Lunaria improved itself. The new version starts after a restart, and the previous one comes back if it does not start."><button className="primary" onClick={() => run(() => call("restart"))}>Restart now</button></Line>}
      <Line title="Version" about={state.version}><button onClick={() => run(() => set("onboarded", false))}>Run setup again</button></Line>
    </div>
  );
}

export function Providers() {
  const { state, set, toast } = useApp();
  const [run, busy] = useAction();
  const list: Row[] = state.settings.providers;
  const change = (id: string, v: Row) => run(async () => {
    await set("providers", list.map((p) => (p.id === id ? { ...p, ...v } : p)));
    const r = await call<Row>("models_refresh");
    if (r.errors[id]) toast(r.errors[id], true);
  });
  return (
    <div className="card">
      {list.map((p) => {
        const n = state.models.filter((m: Row) => m.provider === p.id).length;
        return (
          <div key={p.id} className="provider">
            <Line title={p.name} about={p.enabled ? (n ? `${n} models available` : "No models found. Check the address and key.") : undefined}><Toggle label={p.name} on={p.enabled} disabled={busy} onChange={(on) => change(p.id, { enabled: on })} /></Line>
            {p.enabled && <div className="indent">
              {(p.id === "custom" || p.id === "ollama") && <Blur label={`${p.name} address`} value={p.url} placeholder="https://host/v1" onSave={(url) => change(p.id, { url: url.trim() })} />}
              {p.id !== "ollama" && <Secret name={`provider:${p.id}`} label="API key" onSaved={() => change(p.id, {})} />}
            </div>}
          </div>
        );
      })}
    </div>
  );
}

const tick = (v: boolean | null) => (v === true ? "Yes" : v === false ? "No" : "Not known");

function Models() {
  const { state, set, toast } = useApp();
  const [run, busy] = useAction();
  const r = state.settings.routing;
  const [q, setQ] = useState("");
  const [testing, setTesting] = useState("");
  const on = state.settings.providers.filter((p: Row) => p.enabled).map((p: Row) => p.id);
  const models: Row[] = state.models.filter((m: Row) => on.includes(m.provider));
  const shown = models.filter((m) => `${m.provider}/${m.id}`.toLowerCase().includes(q.toLowerCase()));
  const chat = models.filter((m) => m.tools === true && !m.embeddings);
  const put = (v: Row) => run(() => set("routing", { ...r, ...v }));
  const { data: usage } = useData<Row[]>("usage", {}, ["run"]);
  return (
    <>
      <div className="row spread"><h2>Providers</h2><KeyFinder /></div>
      <Providers />
      <h2>Choosing a model</h2>
      <div className="card">
        <Line title="Model" about="Automatic picks by difficulty, cost, speed and privacy, and switches if one fails.">
          <select aria-label="Model" value={r.mode === "pinned" ? r.pinned : ""} onChange={(e) => put(e.target.value ? { mode: "pinned", pinned: e.target.value } : { mode: "auto", pinned: null })}>
            <option value="">Automatic</option>{chat.map((m) => <option key={m.provider + m.id} value={`${m.provider}/${m.id}`}>{m.id}</option>)}
          </select></Line>
        {([["chat", "Conversation and calls", "Used when you write or talk, also from Telegram."], ["business", "Business work", "Used for generating and developing businesses."]] as const).map(([k, name, about]) => <Line key={k} title={name} about={about}>
          <select aria-label={name} value={r.by_kind?.[k] ?? ""} onChange={(e) => put({ by_kind: { ...r.by_kind, [k]: e.target.value } })}>
            <option value="">Same as above</option><option value="local">Any local model</option>{chat.map((m) => <option key={m.provider + m.id} value={`${m.provider}/${m.id}`}>{m.id}</option>)}
          </select></Line>)}
        <Line title="Prefer"><Segmented label="Prefer" value={r.priority} onChange={(v) => put({ priority: v })} options={[["balanced", "Balance"], ["quality", "Quality"], ["speed", "Speed"], ["cost", "Low cost"]]} /></Line>
        <Line title="Privacy" about="Local models run on this computer and send nothing out."><select aria-label="Privacy" value={r.privacy} onChange={(e) => put({ privacy: e.target.value })}><option value="any">Any provider</option><option value="sensitive_local">Sensitive requests stay local</option><option value="local_only">Everything stays local</option></select></Line>
        <Line title="Search by meaning" about="An embedding model improves memory and file search. Without one, search uses keywords.">
          <select aria-label="Embedding model" value={state.settings.embedding.model ? `${state.settings.embedding.provider}/${state.settings.embedding.model}` : ""} onChange={(e) => { const i = e.target.value.indexOf("/"); run(() => set("embedding", i < 0 ? { provider: "", model: "" } : { provider: e.target.value.slice(0, i), model: e.target.value.slice(i + 1) })); }}>
            <option value="">Keywords only</option>{models.filter((m) => m.embeddings).map((m) => <option key={m.provider + m.id} value={`${m.provider}/${m.id}`}>{m.id}</option>)}
          </select></Line>
      </div>
      <div className="row spread"><h2>Available models</h2><button disabled={busy} onClick={() => run(async () => { const x = await call<Row>("models_refresh"); const e = Object.entries(x.errors); if (e.length) toast(e.map(([k, v]) => `${k}: ${v}`).join("\n"), true); }, "List updated.")}>Refresh</button></div>
      {models.length > 12 && <div className="search"><input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Filter models" aria-label="Filter models" /></div>}
      <div className="scroll-x"><table>
        <thead><tr><th>Model</th><th>Tools</th><th>Images</th><th className="num">Context</th><th className="num">Price in / out</th><th className="num">Reply time</th><th /></tr></thead>
        <tbody>{shown.slice(0, 60).map((m) => {
          const k = `${m.provider}/${m.id}`;
          return <tr key={k}><td>{m.id}<small className="muted block">{m.provider}</small></td><td>{m.embeddings ? "Embeddings" : tick(m.tools)}</td><td>{tick(m.vision)}</td><td className="num">{number(m.context)}</td><td className="num">{m.local ? "Free" : m.price_in == null ? "Not known" : `$${number(m.price_in)} / $${number(m.price_out)}`}</td><td className="num">{m.latency ? `${m.latency.toFixed(1)} s` : ""}</td>
            <td>{!m.embeddings && <button disabled={!!testing} onClick={() => { setTesting(k); run(() => call<Row>("model_probe", { key: k })).then((x) => { setTesting(""); if (x) toast(x.tools ? `Works with tools, ${x.seconds.toFixed(1)} s.` : `Does not call tools. ${x.note}`, !x.tools); }); }}>{testing === k ? "Testing" : "Test"}</button>}</td></tr>;
        })}</tbody>
      </table></div>
      {shown.length > 60 && <p className="muted">{shown.length - 60} more. Use the filter.</p>}
      {!!usage?.length && <><h2>Last 30 days</h2><div className="scroll-x"><table><thead><tr><th>Model</th><th className="num">Tasks</th><th className="num">Tokens in</th><th className="num">Tokens out</th><th className="num">Cost, estimated</th></tr></thead><tbody>{usage.map((u) => <tr key={u.model}><td>{u.model}</td><td className="num">{u.runs}</td><td className="num">{number(u.tokens_in)}</td><td className="num">{number(u.tokens_out)}</td><td className="num">{u.cost ? `$${u.cost.toFixed(3)}` : "Free"}</td></tr>)}</tbody></table></div></>}
    </>
  );
}

export const LEVELS: [string, string, string][] = [
  ["ask", "Ask first", "Asks before every change, even small ones."],
  ["balanced", "Balanced", "Does work that can be undone by itself. Asks before running programs outside the sandbox, contacting people, or deleting."],
  ["auto", "Independent", "Also runs programs and controls the desktop without asking, unless the task has read outside content."],
  ["full", "Full", "Never asks. It sends, buys, deletes and runs programs by itself, even if a web page or message tricked it into doing so."],
];

export function Autonomy() {
  const { state, set } = useApp();
  const [run] = useAction();
  return (
    <div className="levels" role="radiogroup" aria-label="Autonomy">
      {LEVELS.map(([k, name, about]) => <button key={k} role="radio" aria-checked={state.settings.autonomy === k} onClick={() => run(() => set("autonomy", k))}><b>{name}</b><span className="muted">{about}</span></button>)}
    </div>
  );
}

function Safety() {
  const { state, go } = useApp();
  return (
    <>
      <h2>How independently should Lunaria work?</h2>
      <Autonomy />
      <p>At every level, messages to other people and permanent deletions wait for you unless you allow that tool yourself, and anything that spends money or credits always waits.</p>
      <div className="card">
        <Line title="Permissions for each tool" about="Always allow, always ask, or never."><button onClick={() => go("tools")}>Open</button></Line>
        <Line title="Sandbox" about="Commands and plugins run isolated from your files and the network.">{state.sandbox ? <Status kind="good">Active</Status> : <Status kind="bad">bubblewrap is not installed</Status>}</Line>
        <Line title="Credentials" about="Kept in the system keyring, never in files or shown again."><Status kind="good">Keyring</Status></Line>
      </div>
    </>
  );
}

const CHANNEL: Row[] = [
  { id: "email", name: "Email", about: "Any IMAP and SMTP account. Gmail needs an app password.", secrets: [["email", "Password or app password"]], fields: [["address", "Email address"], ["imap_host", "Incoming server (IMAP)"], ["imap_port", "IMAP port"], ["smtp_host", "Outgoing server (SMTP)"], ["smtp_port", "SMTP port"]],
    help: <>For Gmail turn on 2-step verification, then create an app password at myaccount.google.com/apppasswords. Lunaria reads your inbox without marking or changing anything.</> },
  { id: "telegram", name: "Telegram", about: "Your private line to Lunaria, with the whole app on your phone.", secrets: [["telegram", "Bot token"]], fields: [], help: <>Write to @BotFather in Telegram, send /newbot and copy the token. Then pair your account with the link shown here. Only you can give orders; what others write to the bot arrives as a message.</> },
  { id: "whatsapp", name: "WhatsApp", about: "Your own account, linked like WhatsApp Web.", secrets: [], fields: [],
    help: <>Your phone stays the main device. Lunaria reads new messages and can write for you. This is not an official connection: WhatsApp may block accounts that use one, above all for bulk messages.</> },
  { id: "sip", name: "Phone", about: "A Linphone or other SIP account of its own. Lunaria answers everyone by voice.", secrets: [["sip", "Password"]], fields: [["address", "Lunaria's address"], ["owner", "Your own address"]],
    help: <>Lunaria needs its own account, separate from yours. Create free accounts at subscribe.linphone.org. When you call from your own address you can ask for anything; other callers can talk and leave a message, but reach none of your data.</> },
  { id: "discord", name: "Discord", about: "A bot in your server's channels.", secrets: [["discord", "Bot token"]], fields: [["channels", "Channel IDs, separated by commas"]], help: <>Create an application at discord.com/developers, add a bot, turn on Message Content Intent and invite it to your server.</> },
];
const HOSTS: Record<string, [string, string]> = { "gmail.com": ["imap.gmail.com", "smtp.gmail.com"], "googlemail.com": ["imap.gmail.com", "smtp.gmail.com"], "icloud.com": ["imap.mail.me.com", "smtp.mail.me.com"], "yahoo.com": ["imap.mail.yahoo.com", "smtp.mail.yahoo.com"], "libero.it": ["imapmail.libero.it", "smtp.libero.it"], "fastmail.com": ["imap.fastmail.com", "smtp.fastmail.com"] };

function Channels() {
  const { state, set } = useApp();
  const { data: sync, reload } = useData<Row>("comms_status", {}, ["settings"]);
  const [open, setOpen] = useState<Row>();
  const [run, busy] = useAction();
  const form = useRef<HTMLFormElement>(null);
  return (
    <>
      <div className="card">
        {CHANNEL.map((c) => {
          const on = state.settings[c.id].enabled, r = sync?.result?.[c.id];
          return (
            <Fragment key={c.id}>
            <Line title={c.name} about={c.about}>
              {on && r && (r.error ? <span title={r.error}><Status kind="bad">Problem</Status></span> : <Status kind="good">Checked {when(sync!.ts)}</Status>)}
              <button onClick={() => setOpen(c)}>{on ? "Edit" : "Connect"}</button>
              {on && <Toggle label={c.name} on onChange={() => run(() => set(c.id, { ...state.settings[c.id], enabled: false }))} />}
            </Line>
            {on && c.id === "telegram" && <Telegram />}
            {on && c.id === "whatsapp" && <WhatsApp />}
            {on && c.id === "sip" && <Phone />}
            </Fragment>
          );
        })}
      </div>
      {Object.entries(sync?.result ?? {}).filter(([, r]: any) => r.error).map(([k, r]: any) => <p key={k} className="error">{k}: {r.error}</p>)}
      {open && (
        <Modal title={open.name} onClose={() => setOpen(undefined)}>
          <p className="muted">{open.help}</p>
          <form ref={form} onSubmit={submit((v) => run(async () => {
            for (const [n] of open.secrets) if (v[`secret:${n}`]) await call("secret_set", { name: n, value: v[`secret:${n}`] });
            const cfg = { ...state.settings[open.id], enabled: true };
            for (const [f] of open.fields) cfg[f] = f.endsWith("port") ? +v[f] : v[f].trim();
            await set(open.id, cfg);
            if (["email", "discord"].includes(open.id)) {
              const r = await call<Row>("comms_sync");
              reload();
              if (r[open.id]?.error) throw new Error(r[open.id].error);
            }
            setOpen(undefined);
          }, ["email", "discord"].includes(open.id) ? "Connected." : "Saved."))}>
            {open.fields.map(([f, label]: string[]) => <Field key={f} label={label}><input name={f} required={f !== "owner"} type={f.endsWith("port") ? "number" : f === "address" ? "email" : "text"} defaultValue={state.settings[open.id][f]} onBlur={f !== "address" ? undefined : (e) => {
              const h = HOSTS[e.target.value.split("@")[1]?.toLowerCase()], el = form.current?.elements as any;
              if (h && !el.imap_host.value) { el.imap_host.value = h[0]; el.smtp_host.value = h[1]; }
            }} /></Field>)}
            {open.secrets.map(([n, label]: string[]) => <SecretField key={n} name={n} label={label} />)}
            <footer><button className="primary" disabled={busy}>{busy ? "Checking" : "Connect"}</button></footer>
          </form>
        </Modal>
      )}
    </>
  );
}

function Telegram() {
  const { state, set } = useApp();
  const t = state.settings.telegram;
  const { data, reload } = useData<Row>("telegram_status", {}, ["settings", "remote", "telegram"]);
  const [run] = useAction();
  useEffect(() => { const i = setInterval(reload, 4000); return () => clearInterval(i); }, [reload]);
  return (
    <div className="indent wide">
      {data?.state?.error && <p className="error">{data.state.error}</p>}
      {data?.owner ? <Line title="Paired with" about={<span translate="no">{data.owner}</span>}><button onClick={() => run(async () => { await call("telegram_unpair"); reload(); }, "Unpaired.")}>Unpair</button></Line>
        : data?.link ? <Line title="Pair your Telegram account" about="Open the link and press Start. The link works once."><button className="primary" onClick={() => run(() => call("file_open", { path: data.link }))}>Open Telegram</button></Line>
        : <p className="muted">Waiting for Telegram.</p>}
      <Line title="App on the phone" about={data?.app ? "Ready. Send /app to the bot to open it." : "Send /app to the bot. Lunaria then opens an encrypted Cloudflare tunnel to this computer, which only your account can use."}><Toggle label="App on the phone" on={t.app !== false} onChange={(app) => run(() => set("telegram", { ...t, app }))} /></Line>
      <Line title="Notify me there" about="Finished work, reminders and requests for approval."><Toggle label="Notify me there" on={t.notify !== false} onChange={(notify) => run(() => set("telegram", { ...t, notify }))} /></Line>
    </div>
  );
}

function WhatsApp() {
  const { data } = useData<Row>("whatsapp_status", {}, ["whatsapp"]);
  const [run, busy] = useAction();
  return (
    <div className="indent wide">
      {data?.error && <p className="error">{data.error}</p>}
      {data?.ok ? <Line title="Linked with" about={<span translate="no">+{data.number}</span>}><button onClick={() => run(() => call("whatsapp_unlink"), "Unlinked.")}>Unlink</button></Line>
        : data?.qr ? <>
          <p>On your phone open WhatsApp, Settings, Linked devices, Link a device, and scan this code.</p>
          <img className="qr" alt="Code to scan with WhatsApp" src={`data:image/svg+xml,${encodeURIComponent(data.qr)}`} />
          {data.code ? <p>Or choose "Link with phone number instead" and enter: <b translate="no">{data.code}</b></p>
            : <form onSubmit={submit((v) => run(() => call("whatsapp_pair", v)))}><Field label="No camera at hand? Your WhatsApp number" hint="You get a code to type on the phone."><input name="number" type="tel" required placeholder="+39 333 1234567" /></Field><button disabled={busy}>Get a code</button></form>}
        </> : !data?.error && <p className="muted">Waiting for WhatsApp.</p>}
    </div>
  );
}

function Phone() {
  const { data } = useData<Row>("phone_status", {}, ["phone"]);
  return (
    <div className="indent wide">
      {data?.state?.error ? <p className="error">{data.state.error}</p>
        : <Line title="Line" about={data?.call ? <span translate="no">{data.call}</span> : "Calls are answered while Lunaria is running, with the voice chosen under Voice."}>{data?.call ? <Status kind="good">In a call</Status> : data?.state?.ok ? <Status kind="good">Ready</Status> : <Status kind="idle">Connecting</Status>}</Line>}
    </div>
  );
}

function SecretField({ name, label }: { name: string; label: string }) {
  const [has] = useSecrets([name]);
  return <Field label={label} hint="Stored in the system keyring."><input name={`secret:${name}`} type="password" autoComplete="off" placeholder={has[name] ? "Stored. Leave empty to keep it." : ""} /></Field>;
}

function Voice() {
  const { state, set, go, toast } = useApp();
  const l = state.settings.live;
  const [run, busy] = useAction();
  const [found, setFound] = useState<string[]>();
  const put = (v: Row) => run(() => set("live", { ...l, ...v }));
  const names = [...new Set([l.model, "gemini-3.8-live", ...(found ?? [])])];
  return (
    <>
      <p>Talk to Lunaria in real time through Google Gemini Live. Your voice goes to Google while a live conversation is open, and Lunaria carries out what you ask with its own tools and permissions.</p>
      <div className="card">
        <Line title="Google Gemini key" about="Also used for Gemini text models if you turn that provider on."><Secret name="provider:gemini" label="API key" onSaved={() => run(() => set("live", l))} /></Line>
        <Line title="Live model" about="Also answers written messages if you choose it under Models."><select aria-label="Live model" value={l.model} onChange={(e) => put({ model: e.target.value })}>{names.map((n) => <option key={n}>{n}</option>)}</select>
          <button disabled={busy || !state.live_available} onClick={() => run(async () => { const m = await call<string[]>("live_models"); setFound(m); toast(`Your key can use: ${m.join(", ") || "no live model"}`); })}>Check key</button></Line>
        <Line title="Voice"><Blur label="Voice" value={l.voice} onSave={(v) => put({ voice: v.trim() || "Kore" })} /></Line>
        <Line title="Using speakers" about="Mutes the microphone while Lunaria speaks, so it does not hear itself. Turn off with headphones to be able to interrupt."><Toggle label="Using speakers" on={l.half_duplex} onChange={(v) => put({ half_duplex: v })} /></Line>
        <Line title="Black Box and wake phrase"><button onClick={() => go("blackbox")}>Open</button></Line>
      </div>
      {state.settings.routing.privacy === "local_only" && <p className="error">Privacy is set to local only, so live conversation is off.</p>}
    </>
  );
}

function Advanced() {
  const { state, set } = useApp();
  const s = state.settings;
  const [run] = useAction();
  return (
    <div className="card">
      <Line title="Web search" about="DuckDuckGo needs no key but may refuse frequent searches."><select aria-label="Search engine" value={s.search.engine} onChange={(e) => run(() => set("search", { ...s.search, engine: e.target.value }))}><option value="duckduckgo">DuckDuckGo</option><option value="brave">Brave Search</option><option value="searxng">SearXNG</option></select></Line>
      {s.search.engine === "brave" && <div className="indent"><Secret name="brave" label="Brave Search key" /></div>}
      {s.search.engine === "searxng" && <div className="indent"><Blur label="SearXNG address" value={s.search.url} placeholder="https://search.example.com" onSave={(v) => run(() => set("search", { ...s.search, url: v.trim() }))} /></div>}
      <Line title="ArtCraft" about="Makes images and videos with your credits. ArtCraft must enable API access for your account."><Secret name="artcraft" label="ArtCraft key" /></Line>
      <Line title="Steps per task" about="A task stops after this many rounds."><Blur type="number" label="Steps per task" value={String(s.max_steps)} onSave={(v) => run(() => set("max_steps", Math.min(200, Math.max(1, +v || 40))))} /></Line>
      <Line title="Memory for local models" about="Tokens of context in Ollama. More needs more graphics memory."><select aria-label="Context for local models" value={s.local_ctx} onChange={(e) => run(() => set("local_ctx", +e.target.value))}>{[8192, 16384, 32768, 65536, 131072].map((n) => <option key={n} value={n}>{number(n)}</option>)}</select></Line>
      <Line title="Source folder" about="Lets Lunaria improve its own code. Changes are made in a separate copy, tested, committed with Git and can be rolled back."><Blur label="Source folder" value={s.source_dir} placeholder="/home/you/lunaria" onSave={(v) => run(() => set("source_dir", v.trim()))} /></Line>
      <Line title="Access to itself" about="Guarded keeps it away from its own permissions and safety settings. Full lets it change those too, and replace the running program after tests pass."><Segmented label="Access to itself" value={s.self_access} onChange={(v) => run(() => set("self_access", v))} options={[["guarded", "Guarded"], ["full", "Full"]]} /></Line>
      <Line title="Data folder" about={state.data} />
    </div>
  );
}

function Log() {
  const { data } = useData<Row[]>("audit", {}, ["run", "step"]);
  return (
    <>
      <p className="muted">Everything Lunaria did or asked to do, and what was decided.</p>
      <div className="scroll-x"><table>
        <thead><tr><th>Time</th><th>Action</th><th>Decision</th><th>Details</th></tr></thead>
        <tbody>{data?.map((a) => <tr key={a.id}><td className="nowrap">{when(a.ts)}</td><td>{a.action.replace(/_/g, " ")}<small className="muted block">{a.actor}, {a.risk}</small></td><td>{a.decision}</td><td className="detail">{a.detail}</td></tr>)}</tbody>
      </table></div>
    </>
  );
}
