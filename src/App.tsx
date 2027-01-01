import { Building2, LayoutGrid, AlarmClock, AudioLines, Brain, BriefcaseBusiness, CalendarDays, ChartNoAxesCombined, Folder, ListChecks, type LucideIcon, Mail, MessageCircle, PanelLeft, PanelsTopLeft, Settings as Gear, ShieldAlert, Wrench } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { call, type Row, useEvent } from "./api";
import { type App as Ctx, AppContext, useAction } from "./ui";
import { follow } from "./t";
import { label } from "./util";
import Assistant from "./views/Assistant";
import Automations from "./views/Automations";
import BlackBox from "./views/BlackBox";
import Business from "./views/Business";
import Calendar from "./views/Calendar";
import Communications from "./views/Communications";
import Dashboards from "./views/Dashboards";
import Files from "./views/Files";
import Memory from "./views/Memory";
import Office from "./views/Office";
import Onboarding from "./views/Onboarding";
import Settings from "./views/Settings";
import Tasks from "./views/Tasks";
import Tools from "./views/Tools";
import Workspace from "./views/Workspace";

const VIEWS: Record<string, [string, LucideIcon, () => React.ReactNode]> = {
  assistant: ["Assistant", MessageCircle, Assistant],
  workspace: ["Workspace", PanelsTopLeft, Workspace],
  communications: ["Communications", Mail, Communications],
  calendar: ["Calendar", CalendarDays, Calendar],
  tasks: ["Tasks", ListChecks, Tasks],
  office: ["The Office", Building2, Office],
  files: ["Files", Folder, Files],
  business: ["Business", BriefcaseBusiness, Business],
  dashboards: ["Dashboards", ChartNoAxesCombined, Dashboards],
  blackbox: ["Black Box", AudioLines, BlackBox],
  memory: ["Memory", Brain, Memory],
  automations: ["Automations", AlarmClock, Automations],
  tools: ["Tools", Wrench, Tools],
  settings: ["Settings", Gear, Settings],
};

export default function App() {
  const [state, setState] = useState<Row>();
  const [view, setView] = useState<[string, any]>(["assistant", undefined]);
  const [all, setAll] = useState(false);
  const [narrow, setNarrow] = useState(localStorage.sidebar === "narrow");
  const [toasts, setToasts] = useState<{ id: number; text: string; bad?: boolean }[]>([]);
  const [failed, setFailed] = useState("");

  const load = useCallback(() => call("state").then((s) => { if (!follow(s.settings.language)) { setState(s); setFailed(""); } }, (e) => setFailed(e.message)), []);
  useEffect(() => void load(), [load]);
  const toast = useCallback((text: string, bad?: boolean) => {
    const id = Math.random();
    setToasts((t) => [...t.slice(-3), { id, text, bad }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), bad ? 9000 : 4000);
  }, []);
  useEvent("*", (d, kind) => {
    if (["run", "approval", "approval_done", "settings", "lagged", "selfdev"].includes(kind) || (kind === "changed" && d === "comms")) load();
    if (kind === "blackbox") setState((s) => s && { ...s, blackbox: d, live: d.live });
    if (kind === "live" && d.state === "ended" && d.error) toast(d.error, true);
  });

  const theme = state?.settings.theme ?? "system";
  useEffect(() => {
    const q = matchMedia("(prefers-color-scheme: dark)");
    const apply = () => (document.documentElement.dataset.theme = theme === "system" ? (q.matches ? "dark" : "light") : theme);
    apply();
    q.addEventListener("change", apply);
    return () => q.removeEventListener("change", apply);
  }, [theme]);

  const go = useCallback((v: string, arg?: any) => setView([v, arg]), []);
  const app = useMemo<Ctx | null>(() => state ? {
    state, go, toast, arg: view[1],
    set: async (key, value) => { await call("setting_set", { key, value }); await load(); },
    ask: (text) => { go("assistant"); call("send", { text }).catch((e) => toast(e.message, true)); },
  } : null, [state, go, toast, view, load]);

  if (!app || !state) return <div className="boot">{failed ? <><h1>Lunaria could not start</h1><p>{failed}</p><button onClick={load}>Try again</button></> : <i className="presence working" />}</div>;
  const View = VIEWS[view[0]][2];
  const mic = state.blackbox.microphone_open;
  const fold = () => { localStorage.sidebar = narrow ? "wide" : "narrow"; setNarrow(!narrow); };

  return (
    <AppContext.Provider value={app}>
      {!state.settings.onboarded ? <Onboarding /> : (
        <div className={narrow ? "shell narrow" : "shell"}>
          <nav className={all ? "sidebar glass all" : "sidebar glass"} aria-label="Sections">
            <div className="brand">
              <i className={`presence ${state.running.length ? "working" : ""}`} aria-hidden />
              <b>Lunaria</b>
              <button className="icon" aria-label={narrow ? "Expand sidebar" : "Collapse sidebar"} title={narrow ? "Expand" : "Collapse"} onClick={fold}><PanelLeft size={18} /></button>
            </div>
            <ul onClick={() => setAll(false)}>
              {Object.entries(VIEWS).map(([k, [name, Icon]]) => (
                <li key={k} className={k === "settings" ? "last" : ""}>
                  <button aria-current={view[0] === k ? "page" : undefined} title={narrow ? name : undefined} onClick={() => go(k)}>
                    <Icon size={18} /><span>{name}</span>
                    {k === "communications" && state.unread > 0 && <em>{state.unread}</em>}
                  </button>
                </li>
              ))}
            </ul>
            <button className="more" aria-expanded={all} onClick={() => setAll(!all)}><LayoutGrid size={18} /><span>Menu</span></button>
            {mic && (
              <button className="recording" onClick={() => go("blackbox")} title="The microphone is on. Open Black Box.">
                <i /><span>{state.live ? "Live conversation" : "Microphone on"}</span>
              </button>
            )}
          </nav>
          <main key={view[0]}><View /></main>
        </div>
      )}
      <Approvals list={state.approvals} />
      <div className="toasts" role="status">{toasts.map((t) => <div key={t.id} className={t.bad ? "glass bad" : "glass"}>{t.text}</div>)}</div>
    </AppContext.Provider>
  );
}

const WHY: Record<string, string> = {
  write: "Changes something on this computer.", exec: "Runs outside the sandbox or controls this computer.", external: "Reaches other people or an outside service.",
  destructive: "Cannot be undone.", financial: "Spends money or credits.", read: "Reads information.",
};

function Approvals({ list }: { list: Row[] }) {
  const [run, busy] = useAction();
  const a = [...list].sort((x, y) => x.ts - y.ts)[0];
  if (!a) return null;
  const answer = (n: number) => run(() => call("approve", { id: a.id, answer: n }));
  return (
    <section className="approval glass" role="alertdialog" aria-labelledby="ap-t" aria-describedby="ap-d">
      <h2 id="ap-t"><ShieldAlert size={18} /> Allow this? {label(a.tool)}</h2>
      <p id="ap-d">{WHY[a.risk]}{a.tainted && " This task has read content written by others, so check that the request is really yours."}</p>
      <dl>{Object.entries({ ...a.args, ...a.affects }).filter(([, v]) => v !== "" && v !== null).map(([k, v]) => <div key={k}><dt>{k.replace(/_/g, " ")}</dt><dd>{typeof v === "string" ? v : JSON.stringify(v, null, 1)}</dd></div>)}</dl>
      <footer>
        {list.length > 1 && <span className="muted">{list.length - 1} more waiting</span>}
        <button disabled={busy} onClick={() => answer(0)}>Don't allow</button>
        {["read", "write", "exec"].includes(a.risk) && <button disabled={busy} onClick={() => answer(2)}>Allow for this task</button>}
        <button className="primary" disabled={busy} onClick={() => answer(1)}>Allow once</button>
      </footer>
    </section>
  );
}
