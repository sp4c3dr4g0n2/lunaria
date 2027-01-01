import { useState } from "react";
import { call } from "../api";
import { Field, Segmented, Status, useAction, useApp } from "../ui";
import { KeyFinder } from "./KeyFinder";
import { Autonomy, Providers } from "./Settings";

export default function Onboarding() {
  const { state, set, go, toast } = useApp();
  const [step, setStep] = useState(0);
  const [name, setName] = useState(state.settings.user_name);
  const [run, busy] = useAction();
  const r = state.settings.routing;
  const on = state.settings.providers.filter((p: any) => p.enabled).map((p: any) => p.id);
  const usable = state.models.filter((m: any) => on.includes(m.provider) && m.tools && !m.embeddings);
  const finish = (view: string, arg?: string) => run(async () => { await set("onboarded", true); go(view, arg); });
  const test = () => run(async () => {
    const key = r.mode === "pinned" ? r.pinned : `${usable[0].provider}/${usable[0].id}`;
    const x = await call("model_probe", { key });
    if (!x.tools) throw new Error("This model answered but did not use the tool. Choose another one.");
    toast(`It works, ${x.seconds.toFixed(1)} s.`);
  });
  const steps = [
    <>
      <h1>Welcome to Velatura</h1>
      <p>An assistant that does the work: messages, calendar, files, research, and whole businesses. It runs on this computer, and your data stays here unless you choose a cloud model.</p>
      <Field label="What should I call you?"><input value={name} onChange={(e) => setName(e.target.value)} autoFocus maxLength={60} /></Field>
      <Field label="Language"><Segmented label="Language" value={/^it/i.test(state.settings.language) ? "it" : state.settings.language ? "en" : ""} onChange={(v) => run(() => set("language", v))} options={[["", "Same as system"], ["it", "Italiano"], ["en", "English"]]} /></Field>
      <Field label="Appearance"><Segmented label="Appearance" value={state.settings.theme} onChange={(v) => run(() => set("theme", v))} options={[["system", "System"], ["light", "Light"], ["dark", "Dark"]]} /></Field>
    </>,
    <>
      <h1>Choose who does the thinking</h1>
      <p>Turn on at least one provider. Ollama is free and private. Cloud models are more capable and cost money.</p>
      <div><KeyFinder /></div>
      <Providers />
      {usable.length > 0 ? (
        <Field label="Model" hint="Automatic picks for each request. With small local models, choosing one you know works better.">
          <span className="row"><select value={r.mode === "pinned" ? r.pinned : ""} onChange={(e) => run(() => set("routing", { ...r, mode: e.target.value ? "pinned" : "auto", pinned: e.target.value || null }))}><option value="">Automatic</option>{usable.map((m: any) => <option key={m.provider + m.id} value={`${m.provider}/${m.id}`}>{m.id}{m.size_gb ? `, ${m.size_gb.toFixed(1)} GB` : ""}</option>)}</select>
            <button type="button" disabled={busy} onClick={test}>{busy ? "Testing" : "Test"}</button></span>
        </Field>
      ) : <Status kind="warn">No model that can use tools was found yet.</Status>}
    </>,
    <>
      <h1>Set the limits</h1>
      <p>You can change this at any time, also for each tool.</p>
      <Autonomy />
      <p className="muted">Anything that spends money always waits for you, and every action is recorded in the activity log.</p>
      {!state.sandbox && <p className="error">The sandbox is not available. Install the bubblewrap package, or every command will need your approval.</p>}
    </>,
    <>
      <h1>Ready</h1>
      <p>Connect your mail and chats now, or start with a request. The microphone stays off until you turn it on.</p>
      <div className="row wrap"><button className="primary" onClick={() => finish("assistant")}>Start</button><button onClick={() => finish("settings", "channels")}>Connect channels</button><button onClick={() => finish("settings", "voice")}>Set up voice</button></div>
    </>,
  ];
  return (
    <div className="onboarding">
      <section className="glass">
        <div className="steps-dots" role="img" aria-label={`Step ${step + 1} of ${steps.length}`}>{steps.map((_, i) => <i key={i} className={i <= step ? "on" : ""} />)}</div>
        <div className="onboarding-body" key={step}>{steps[step]}</div>
        <footer>
          {step > 0 && <button onClick={() => setStep(step - 1)}>Back</button>}
          {step < steps.length - 1 && <button className="primary" onClick={() => { if (step === 0) run(() => set("user_name", name.trim())); setStep(step + 1); }}>{step === 1 && !usable.length ? "Skip for now" : "Continue"}</button>}
        </footer>
      </section>
    </div>
  );
}
