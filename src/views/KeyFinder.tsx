import { KeyRound } from "lucide-react";
import { useState } from "react";
import { call, type Row } from "../api";
import { Empty, Modal, useAction, useApp } from "../ui";

const NAMES: Record<string, string> = { telegram: "Telegram bot", discord: "Discord bot", brave: "Brave Search", artcraft: "ArtCraft", email: "Email" };

/** Finds keys saved by other programs on this computer. Values are never sent to the page. */
export function KeyFinder() {
  const { state, toast } = useApp();
  const [run, busy] = useAction();
  const [found, setFound] = useState<Row[]>();
  const [pick, setPick] = useState<string[]>([]);
  const name = (n: string) => state.settings.providers.find((p: Row) => `provider:${p.id}` === n)?.name ?? NAMES[n] ?? n;
  // Each service holds one key, so choosing another one for it replaces the choice.
  const choose = (f: Row) => setPick(pick.includes(f.id) ? pick.filter((x) => x !== f.id) : [...pick.filter((x) => found!.find((y) => y.id === x)?.name !== f.name), f.id]);
  return (
    <>
      <button type="button" disabled={busy} onClick={() => run(async () => { setPick([]); setFound(await call<Row[]>("keys_scan")); })}><KeyRound size={16} /> {busy && !found ? "Searching" : "Find keys on this computer"}</button>
      {found && (
        <Modal title="Keys on this computer" onClose={() => setFound(undefined)}>
          {found.length ? <p className="muted">Found in settings of other programs. Choose the ones Velatura may use. They are copied to the system keyring and the originals stay as they are.</p>
            : <Empty icon={<KeyRound size={28} />} title="No keys found">You can add them by hand next to each provider.</Empty>}
          <ul className="rows">{found.map((f) => (
            <li key={f.id}><label className="item"><input type="checkbox" className="check" disabled={f.stored} checked={f.stored || pick.includes(f.id)} onChange={() => choose(f)} />
              <span><b>{name(f.name)}</b><small className="muted" translate="no">{f.from.join(", ")}</small></span>{f.stored && <small className="muted">In use</small>}</label></li>
          ))}</ul>
          <footer><button onClick={() => setFound(undefined)}>Close</button>
            {found.length > 0 && <button className="primary" disabled={busy || !pick.length} onClick={() => run(async () => {
              await call("keys_import", { ids: pick });
              setFound(undefined);
              const r = await call<Row>("models_refresh");
              const bad = Object.entries(r.errors);
              if (bad.length) toast(bad.map(([k, v]) => `${k}: ${v}`).join("\n"), true);
            }, "Keys imported.")}>{busy ? "Importing" : "Use these"}</button>}</footer>
        </Modal>
      )}
    </>
  );
}
