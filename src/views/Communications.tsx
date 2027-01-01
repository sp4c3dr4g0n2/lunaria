import { Mail, Paperclip, PenLine, Phone, RefreshCw, Search, Send, Sparkles, Trash2, UserRound } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { call, type Row, useData } from "../api";
import { DeleteButton, Empty, Field, Modal, Page, remove, Segmented, submit, useAction, useApp } from "../ui";
import { parse, when } from "../util";

const CHANNELS: Record<string, string> = { email: "Email", telegram: "Telegram", whatsapp: "WhatsApp", discord: "Discord", call: "Calls" };

export default function Communications() {
  const { state, go, toast } = useApp();
  const [channel, setChannel] = useState("");
  const [query, setQuery] = useState("");
  const [tab, setTab] = useState<"messages" | "contacts">("messages");
  const { data, error } = useData<Row[]>("comms", { channel, query }, ["comms", "contacts"]);
  const [open, setOpen] = useState<Row>();
  const [write, setWrite] = useState<Row>();
  const [dial, setDial] = useState(false);
  const [run, busy] = useAction();
  const on = Object.keys(CHANNELS).filter((c) => state.settings[c]?.enabled);
  const sync = () => run(async () => {
    const r = await call<Row>("comms_sync");
    const bad = Object.entries(r).filter(([, v]) => v.error);
    toast(bad.length ? bad.map(([k, v]) => `${CHANNELS[k]}: ${v.error}`).join("\n") : `${Object.values(r).reduce((n, v) => n + (v.new ?? 0), 0)} new messages`, bad.length > 0);
  });

  return (
    <Page wide title="Communications" actions={
      <>
        <Segmented label="View" value={tab} onChange={setTab} options={[["messages", "Messages"], ["contacts", "Contacts"]]} />
        <button className="icon" aria-label="Get new messages" title="Get new messages" disabled={busy || !on.length} onClick={sync}><RefreshCw size={16} className={busy ? "spin" : ""} /></button>
        <button className="icon" aria-label="Call" title="Call" onClick={() => setDial(true)}><Phone size={16} /></button>
        <button className="primary" onClick={() => setWrite({ channel: on[0] ?? "email" })}><PenLine size={16} /> Write</button>
      </>}>
      {tab === "contacts" ? <Contacts onWrite={setWrite} /> : !on.length && !data?.length && !query ? (
        <Empty icon={<Mail size={28} />} title="No channel is connected">
          <p>Connect email, Telegram, WhatsApp or Discord to read and answer everything in one place.</p>
          <button className="primary" onClick={() => go("settings", "channels")}>Connect a channel</button>
        </Empty>
      ) : (
        <div className="mail">
          <div className="mail-list">
            <div className="search"><Search size={16} /><input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search messages" aria-label="Search messages" />
              <select aria-label="Channel" value={channel} onChange={(e) => setChannel(e.target.value)}><option value="">All</option>{Object.entries(CHANNELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}</select></div>
            {error && <p className="error">{error}</p>}
            {data && !data.length && <p className="muted pad">No messages.</p>}
            <ul className="rows">
              {data?.map((m) => (
                <li key={m.id}>
                  <button className={`item${m.unread_count ? " unread" : ""}`} aria-pressed={open?.thread === m.thread && open?.channel === m.channel} onClick={() => setOpen(m)}>
                    <span><b>{m.contact ?? (m.direction === "in" ? m.sender : m.recipient)}</b><span className="clamp1">{m.subject || m.preview}</span>
                      <small className="muted">{CHANNELS[m.channel] ?? m.channel}{m.direction === "draft" && ", draft"}{m.status.startsWith("failed") && ", not sent"}</small></span>
                    <time>{when(m.ts)}</time>
                  </button>
                </li>
              ))}
            </ul>
          </div>
          {open ? <Thread key={open.channel + open.thread} head={open} onEdit={setWrite} /> : <Empty title="Choose a conversation" />}
        </div>
      )}
      {write && <Compose draft={write} onClose={() => setWrite(undefined)} />}
      {dial && (
        <Modal title="Call" onClose={() => setDial(false)}>
          <form onSubmit={submit((v) => run(() => call<string>("call_start", v)).then((r) => r && (toast(r), setDial(false))))}>
            <p className="muted">Lunaria calls and speaks with its own voice. What was said appears here afterwards.</p>
            <Field label="SIP address or number"><input name="address" required autoFocus placeholder="anna@sip.linphone.org" /></Field>
            <Field label="What is the call about?"><textarea name="purpose" required rows={3} placeholder="Ask whether the table for Friday at eight is confirmed." /></Field>
            <footer>
              <button type="button" onClick={() => run(() => call<string>("call_control", { action: "hangup" }))}>Hang up</button>
              <button className="primary" disabled={busy}>{busy ? "Calling" : "Call"}</button>
            </footer>
          </form>
        </Modal>
      )}
    </Page>
  );
}

function Thread({ head, onEdit }: { head: Row; onEdit: (d: Row) => void }) {
  const { ask, toast } = useApp();
  const { data, error } = useData<Row[]>("thread", { channel: head.channel, thread: head.thread }, ["comms"]);
  const [body, setBody] = useState("");
  const [run, busy] = useAction();
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => end.current?.scrollIntoView({ block: "end" }), [data?.length]);
  const last = data?.filter((m) => m.direction === "in").at(-1);
  const send = () => run(() => call<string>("comms_send", { channel: head.channel, to: last?.sender ?? head.recipient, body, ...(last ? { reply_to: last.id } : { subject: head.subject }) })).then((r) => r && (setBody(""), toast(r)));
  return (
    <section className="thread-pane card" aria-label="Conversation">
      <header className="row spread">
        <div><h2>{head.subject || head.contact || head.sender}</h2><small className="muted">{CHANNELS[head.channel]}</small></div>
        <button onClick={() => ask(`Read message ${head.id} with its thread. Summarise it in a few lines, list what is asked of me and any commitments, save those as tasks, and draft a reply for me to review. Do not send it.`)}><Sparkles size={16} /> Summarise and draft</button>
      </header>
      <div className="bubbles">
        {error && <p className="error">{error}</p>}
        {data?.map((m) => (
          <article key={m.id} className={m.direction}>
            <small className="muted">{m.direction === "in" ? m.sender : m.direction === "draft" ? "Draft" : "You"}, {when(m.ts)}</small>
            <p>{m.body}</p>
            {parse<Row[]>(m.attachments, []).map((a) => <button key={a.path} className="quiet" onClick={() => run(() => call("file_open", { path: a.path }))}><Paperclip size={16} /> {a.name || a.path.split("/").pop()}</button>)}
            {m.status.startsWith("failed") && <small className="bad-text">{m.status}</small>}
            {m.direction === "draft" && (
              <div className="row">
                <button className="primary" disabled={busy} onClick={() => run(() => call<string>("comms_send", { draft_id: m.id })).then((r) => r && toast(r))}>Send</button>
                <button onClick={() => onEdit({ ...m, to: m.recipient, draft: m.id })}>Edit</button>
                <button onClick={() => run(() => call("draft_delete", { id: m.id }))}>Discard</button>
              </div>
            )}
          </article>
        ))}
        <div ref={end} />
      </div>
      {head.channel !== "call" && (
        <form className="reply" onSubmit={(e) => (e.preventDefault(), send())}>
          <textarea rows={2} value={body} onChange={(e) => setBody(e.target.value)} placeholder="Write a reply" aria-label="Reply" />
          <button className="send" aria-label="Send reply" disabled={busy || !body.trim()}><Send size={16} /></button>
        </form>
      )}
    </section>
  );
}

function Compose({ draft, onClose }: { draft: Row; onClose: () => void }) {
  const { toast } = useApp();
  const [channel, setChannel] = useState(draft.channel);
  const [run, busy] = useAction();
  const go = (cmd: string) => submit((v) => run(async () => {
    const files = v.attachments ? v.attachments.split("\n").map((x) => x.trim()).filter(Boolean) : [];
    const r = await call<string>(cmd, { ...v, attachments: files });
    // The edited text replaces the old draft only once it is safely stored or sent.
    if (draft.draft) await call("draft_delete", { id: draft.draft });
    toast(r);
    onClose();
  }));
  const form = useRef<HTMLFormElement>(null);
  return (
    <Modal title={draft.draft ? "Edit draft" : "New message"} onClose={onClose} wide>
      <form ref={form} onSubmit={go("comms_send")}>
        <div className="grid2">
          <Field label="Channel"><select name="channel" value={channel} onChange={(e) => setChannel(e.target.value)}>{Object.entries(CHANNELS).filter(([k]) => k !== "call").map(([k, v]) => <option key={k} value={k}>{v}</option>)}</select></Field>
          <Field label="To" hint={{ telegram: "Chat ID. People must write to your bot first.", whatsapp: "Number with country code.", discord: "Channel ID." }[channel as string]}><input name="to" defaultValue={draft.to} required /></Field>
        </div>
        {channel === "email" && <Field label="Subject"><input name="subject" defaultValue={draft.subject} /></Field>}
        <Field label="Message"><textarea name="body" rows={9} defaultValue={draft.body} required /></Field>
        <Field label="Attachments" hint="One file path per line, inside your workspace or a shared folder."><textarea name="attachments" rows={2} defaultValue={parse<Row[]>(draft.attachments, []).map((a) => a.path).join("\n")} /></Field>
        <footer>
          <button type="button" disabled={busy} onClick={() => form.current?.reportValidity() && go("comms_draft")({ preventDefault() {}, currentTarget: form.current } as any)}>Save draft</button>
          <button className="primary" disabled={busy}>Send</button>
        </footer>
      </form>
    </Modal>
  );
}

function Contacts({ onWrite }: { onWrite: (d: Row) => void }) {
  const { data } = useData<Row[]>("contacts", {}, ["contacts"]);
  const [edit, setEdit] = useState<Row>();
  const [run, busy] = useAction();
  return (
    <>
      <div className="row"><button onClick={() => setEdit({ handles: [] })}><UserRound size={16} /> New contact</button></div>
      {data && !data.length && <Empty title="No contacts yet">A contact joins one person's addresses across every channel.</Empty>}
      <ul className="rows">
        {data?.map((c) => (
          <li key={c.id} className="row">
            <button className="item" onClick={() => setEdit(c)}><span><b>{c.name}</b><small className="muted">{c.handles.map((h: Row) => h.address).join(", ")}</small></span></button>
            {c.handles.filter((h: Row) => h.channel !== "sip").slice(0, 1).map((h: Row) => <button key={h.address} className="icon" aria-label={`Write to ${c.name}`} onClick={() => onWrite({ channel: h.channel, to: h.address })}><PenLine size={16} /></button>)}
            <DeleteButton what="contact" onDelete={() => remove("contacts", c.id)}><Trash2 size={16} /></DeleteButton>
          </li>
        ))}
      </ul>
      {edit && (
        <Modal title={edit.id ? "Contact" : "New contact"} onClose={() => setEdit(undefined)}>
          <form onSubmit={submit((v) => run(() => call("contact_save", { name: v.name, notes: v.notes, ...(edit.id ? { id: edit.id } : {}), handles: ["email", "telegram", "whatsapp", "discord", "sip"].filter((c) => v[c]?.trim()).map((c) => ({ channel: c, address: v[c].trim() })) })).then((r) => r && setEdit(undefined)))}>
            <Field label="Name"><input name="name" defaultValue={edit.name} required autoFocus /></Field>
            {["email", "telegram", "whatsapp", "discord", "sip"].map((c) => <Field key={c} label={CHANNELS[c] ?? "SIP"}><input name={c} defaultValue={edit.handles.find((h: Row) => h.channel === c)?.address} /></Field>)}
            <Field label="Notes"><textarea name="notes" rows={3} defaultValue={edit.notes} /></Field>
            <footer><button className="primary" disabled={busy}>Save</button></footer>
          </form>
        </Modal>
      )}
    </>
  );
}
