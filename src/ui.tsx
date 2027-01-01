import { X } from "lucide-react";
import { createContext, type FormEvent, type ReactNode, useContext, useEffect, useRef, useState } from "react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { call, type Row } from "./api";

export type App = { state: Row; go: (view: string, arg?: any) => void; arg: any; toast: (text: string, bad?: boolean) => void; set: (key: string, value: any) => Promise<void>; ask: (text: string) => void };
export const AppContext = createContext<App>(null!);
export const useApp = () => useContext(AppContext);

/** Runs an action, shows its failure, and reports whether it is still working. */
export function useAction() {
  const { toast } = useApp();
  const [busy, setBusy] = useState(false);
  const run = async <T,>(f: () => Promise<T>, done?: string): Promise<T | undefined> => {
    setBusy(true);
    try {
      const v = await f();
      if (done) toast(done);
      return v;
    } catch (e) {
      toast((e as Error).message, true);
    } finally {
      setBusy(false);
    }
  };
  return [run, busy] as const;
}

export function Page({ title, about, actions, children, wide }: { title: string; about?: ReactNode; actions?: ReactNode; children: ReactNode; wide?: boolean }) {
  return (
    <div className={wide ? "page wide" : "page"}>
      <header className="page-head">
        <div>
          <h1>{title}</h1>
          {about && <p className="muted">{about}</p>}
        </div>
        {actions && <div className="row">{actions}</div>}
      </header>
      {children}
    </div>
  );
}

export const Empty = ({ icon, title, children }: { icon?: ReactNode; title: string; children?: ReactNode }) => (
  <div className="empty">
    {icon}
    <h3>{title}</h3>
    {children && <div className="muted">{children}</div>}
  </div>
);

export function Modal({ title, onClose, children, wide }: { title: string; onClose: () => void; children: ReactNode; wide?: boolean }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current;
    d?.showModal();
    return () => d?.close();
  }, []);
  return (
    <dialog ref={ref} className={wide ? "modal wide" : "modal"} aria-label={title} onCancel={(e) => (e.preventDefault(), onClose())}>
      <header>
        <h2>{title}</h2>
        <button className="icon" aria-label="Close" onClick={onClose}><X size={18} /></button>
      </header>
      {children}
    </dialog>
  );
}

export const Field = ({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) => (
  <label className="field">
    <span>{label}</span>
    {children}
    {hint && <small className="muted">{hint}</small>}
  </label>
);

export const Toggle = ({ on, onChange, label, disabled }: { on: boolean; onChange: (on: boolean) => void; label: string; disabled?: boolean }) => (
  <button type="button" role="switch" aria-checked={on} aria-label={label} disabled={disabled} className="toggle" onClick={() => onChange(!on)}><i /></button>
);

/** A line in Settings: text on the left, a control on the right. */
export const Line = ({ title, about, children }: { title: string; about?: ReactNode; children?: ReactNode }) => (
  <div className="line">
    <div>
      <b>{title}</b>
      {about && <small className="muted">{about}</small>}
    </div>
    <div className="row">{children}</div>
  </div>
);

export function Segmented<T extends string | number>({ value, options, onChange, label }: { value: T; options: [T, ReactNode][]; onChange: (v: T) => void; label: string }) {
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {options.map(([v, text]) => <button key={v} type="button" role="radio" aria-checked={v === value} onClick={() => onChange(v)}>{text}</button>)}
    </div>
  );
}

/** Asks before something that cannot be undone. */
export function DeleteButton({ what, onDelete, children }: { what: string; onDelete: () => Promise<any>; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const [run, busy] = useAction();
  return (
    <>
      <button type="button" className="icon" aria-label={`Delete ${what}`} title="Delete" onClick={(e) => (e.stopPropagation(), setOpen(true))}>{children}</button>
      {open && (
        <Modal title={`Delete ${what}?`} onClose={() => setOpen(false)}>
          <p>This cannot be undone.</p>
          <footer>
            <button onClick={() => setOpen(false)}>Keep</button>
            <button className="danger" disabled={busy} onClick={() => run(onDelete).then(() => setOpen(false))}>Delete</button>
          </footer>
        </Modal>
      )}
    </>
  );
}

export const remove = (table: string, id: number) => call("delete", { table, id });

/** Form values by input name; empty text stays empty so that fields can be cleared. */
export function submit(f: (v: Record<string, string>) => void) {
  return (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    f(Object.fromEntries(new FormData(e.currentTarget)) as Record<string, string>);
  };
}

/** Links open in the system browser. Remote images are blocked by the content policy, since loading one could leak data. */
export function Text({ children }: { children: string }) {
  const { toast } = useApp();
  return (
    <div className="md">
      <Markdown remarkPlugins={[remarkGfm]} components={{
        a: ({ href, children }) => <a href={href} title={href} onClick={(e) => { e.preventDefault(); if (href) call("file_open", { path: href }).catch((x) => toast(x.message, true)); }}>{children}</a>,
        img: ({ alt }) => <em>[image: {alt}]</em>,
      }}>{children}</Markdown>
    </div>
  );
}

export const Status = ({ kind, children }: { kind: "good" | "warn" | "bad" | "idle"; children: ReactNode }) => <span className={`status ${kind}`}><i />{children}</span>;
