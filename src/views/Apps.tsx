import { Download, Trash2 } from "lucide-react";
import { useState } from "react";
import { call, remote, type Row, useData, useEvent } from "../api";
import { DeleteButton, Status, useAction } from "../ui";

const title = (id: string) => id.replace(/^./, (c) => c.toUpperCase()).replace(/craft$/, "Craft");

export default function Apps() {
  const { data, reload } = useData<Row[]>("apps", {}, ["apps"]);
  const [run] = useAction();
  const [going, setGoing] = useState<Record<string, number>>({});
  useEvent("app", (d) => setGoing((g) => ({ ...g, [d.id]: d.percent })));
  const install = (ids: string[]) => run(async () => {
    setGoing((g) => ({ ...g, ...Object.fromEntries(ids.map((i) => [i, 0])) }));
    for (const id of ids) try { await call("app_install", { id }); } finally { setGoing(({ [id]: _, ...g }) => g); reload(); }
  }, "Installed.").finally(() => setGoing({}));
  return (
    <>
      <p className="muted">Creative and developer programs that Velatura downloads from their official releases, checks and then uses itself. They work only in your workspace folder.</p>
      {["ArtCraft", "Tools"].map((suite) => {
        const list = data?.filter((a) => a.suite === suite) ?? [], missing = list.filter((a) => !a.version).map((a) => a.id);
        return (
          <section key={suite}>
            <div className="row spread"><h2>{suite === "Tools" ? "Blood language and tools" : "ArtCraft suite"}</h2>{!remote && missing.length > 1 && <button disabled={Object.keys(going).length > 0} onClick={() => install(missing)}><Download size={16} /> Install all</button>}</div>
            <ul className="tiles small">{list.map((a) => (
              <li key={a.id} className="card app">
                <div className="row"><i className="app-mark" aria-hidden style={{ "--h": [...a.id].reduce((n: number, c: string) => n * 31 + c.charCodeAt(0), 7) % 360 } as React.CSSProperties}>{title(a.id)[0]}</i><b className="grow" translate="no">{title(a.id)}</b>{a.version && !remote && <DeleteButton what={title(a.id)} onDelete={() => call("app_remove", { id: a.id }).then(reload)}><Trash2 size={16} /></DeleteButton>}</div>
                <p className="muted">{a.about}</p>
                <div className="row">
                  {going[a.id] !== undefined ? <progress max={100} value={going[a.id]} aria-label={`Installing ${title(a.id)}`} />
                    : a.version ? <>{a.agent ? <Status kind="good">Velatura can use it</Status> : <Status kind="idle">Installed</Status>}<span className="grow" />{a.gui && !remote && <button onClick={() => run(() => call("app_open", { id: a.id }))}>Open</button>}</>
                    : !remote && <button onClick={() => install([a.id])}>Install</button>}
                </div>
              </li>
            ))}</ul>
          </section>
        );
      })}
    </>
  );
}
