//! A door for the agents of the user's studio app: the same tools, through a local socket only this user can open.
//! These agents run by the dozen without anyone watching, so this gate stays stricter than the user's own autonomy, also in full mode.
use crate::{agent::{self, Run}, apps, browser, core::{clip, Ctx}, files, phone, policy::Risk, tools};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path, sync::{atomic::Ordering, Arc}};
use tokio::{io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader}, net::{UnixListener, UnixStream}, sync::Mutex};

/// Changing Lunaria itself, runs that would escape this gate, the screen, for which the studio has its own queue, and the shell, which sees every room; agents have their own sandbox.
const CLOSED: [&str; 8] = ["shell", "self_dev", "self_settings", "background_task", "automation_save", "plan_set", "desktop_input", "screenshot"];
/// The user's private life: once approved, allowed for that agent until Lunaria closes.
const PRIVATE: [&str; 14] = ["comms_sync", "comms_search", "comms_read", "contact_find", "contact_save", "memory_search", "memory_save", "memory_delete", "knowledge_search", "event_list", "clip_search", "clip_make", "call_control", "open"];

/// Tools agents get as they are, always loaded. File tools, memory and the shell exist in the studio itself, inside the room's sandbox.
const GENERIC: [&str; 10] = ["find_tools", "web_search", "web_fetch", "skill_read", "skill_save", "plugin_create", "plugin_list", "app_tools", "artcraft_generate", "artcraft_status"];
/// One line for everyone: calls wait for each other, and a room waits a while before it calls again.
static LINE: Mutex<()> = Mutex::const_new(());
static CALLED: std::sync::Mutex<Option<HashMap<String, std::time::Instant>>> = std::sync::Mutex::new(None);
const BETWEEN_CALLS: std::time::Duration = std::time::Duration::from_secs(15 * 60);

#[derive(Debug, PartialEq)]
enum Gate { Free, Once, Always }

/// A room works only in its own folder: file tools nowhere else, and no argument of any tool may name another room's folder.
fn in_room(core: &Ctx, room: &str, name: &str, args: &Value) -> Result<()> {
    let home = core.workspace.join("studio").join(room);
    if name.starts_with("file_") {
        for k in ["path", "from", "to"] {
            let p = args[k].as_str();
            if p.is_none() && !(k == "path" && matches!(name, "file_list" | "file_search")) { continue }
            let p = p.unwrap_or("");
            files::confine(&if Path::new(p).is_absolute() { p.into() } else { core.workspace.join(p) }, std::slice::from_ref(&home)).ok().with_context(|| format!("this room may only use files in studio/{room}/"))?;
        }
    }
    fn texts<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v { Value::String(s) => out.push(s), Value::Array(l) => l.iter().for_each(|x| texts(x, out)), Value::Object(m) => m.values().for_each(|x| texts(x, out)), _ => {} }
    }
    let (mut all, all_rooms) = (vec![], core.workspace.join("studio"));
    texts(args, &mut all);
    for t in all {
        let p = if Path::new(t).is_absolute() { t.into() } else { core.workspace.join(t) };
        let inside = t.len() < 1000 && !t.contains('\n') && files::confine(&p, std::slice::from_ref(&all_rooms)).is_ok();
        if (inside || (t.contains("..") && t.contains('/') && !t.contains(' '))) && files::confine(&p, std::slice::from_ref(&home)).is_err() { bail!("that path belongs to another room; use studio/{room}/") }
    }
    Ok(())
}

fn gate(name: &str, risk: Risk) -> Gate {
    let app = || name.strip_prefix("mcp__").and_then(|n| n.split_once("__")).is_some_and(|(s, _)| apps::APPS.iter().any(|a| a.id == s));
    match risk {
        Risk::External | Risk::Financial | Risk::Destructive => Gate::Always,
        Risk::Read if !PRIVATE.contains(&name) => Gate::Free,
        _ if PRIVATE.contains(&name) => Gate::Once,
        _ if browser::is(name) => Gate::Once,
        _ if name.starts_with("mcp__") => if app() { Gate::Free } else { Gate::Once },
        Risk::Exec => Gate::Once,
        _ => Gate::Free,
    }
}

async fn answer(core: &Ctx, run: &mut Run, q: &Value) -> Result<Value> {
    let s = |k: &str| q[k].as_str().unwrap_or("");
    match s("what") {
        "list" => {
            let all: Vec<String> = tools::catalog(core).iter().filter(|t| t["origin"] == "built-in" && !CLOSED.contains(&t["name"].as_str().unwrap_or(""))).map(|t| format!("{}: {}", t["name"].as_str().unwrap_or(""), clip(t["about"].as_str().unwrap_or(""), 70))).collect();
            let own: Vec<String> = apps::installed(core, true).iter().map(|a| format!("{}: {}", a.id, a.about)).collect();
            Ok(json!({ "text": format!("TOOLS\n{}\n\nAPPS, loaded with app_tools {{\"app\":\"id\",\"query\":\"what\"}}\n{}", all.join("\n"), own.join("\n")) }))
        }
        "specs" => {
            let denied = core.setting("permissions");
            let v: Vec<Value> = tools::generic(core, run, &GENERIC).into_iter().filter(|t| !CLOSED.contains(&t.name.as_str()) && denied[&t.name] != "deny").map(|t| json!({ "name": t.name, "description": t.description, "schema": t.schema })).collect();
            Ok(json!({ "tools": v }))
        }
        "report" => {
            crate::office::report(core, s("room"), s("who"), s("kind"), s("text"))?;
            Ok(json!({ "text": "ok" }))
        }
        // The user asked to be called by the heads of a room. Only the user's own address, never one from a request.
        "call" => {
            let role = match s("who") { "hr" => "HR", "capo" => "il Capo", _ => bail!("only HR and the boss may call the user") };
            if core.setting("permissions")["call_start"] == "deny" { bail!("the user's settings do not allow call_start") }
            let room = s("room").to_string();
            let _line = LINE.lock().await;
            {
                let mut c = CALLED.lock().unwrap();
                let c = c.get_or_insert_default();
                if c.get(&room).is_some_and(|t| t.elapsed() < BETWEEN_CALLS) { bail!("this room called less than 15 minutes ago") }
                c.insert(room.clone(), std::time::Instant::now());
            }
            core.audit(&run.conv, "call_start", "external", "allowed", &clip(s("purpose"), 1500));
            let name = format!("{role} di {}", room.replace('-', " "));
            // The user may be on the phone with Lunaria.
            for _ in 0..120 {
                match phone::call_owner(core, &name, &clip(s("purpose"), 1500)).await {
                    Err(e) if e.to_string() == phone::BUSY => tokio::time::sleep(std::time::Duration::from_secs(5)).await,
                    r => return Ok(json!({ "text": r? })),
                }
            }
            bail!("the line stayed busy")
        }
        "find" => {
            let found = tools::exec(core, run, "find_tools", &json!({ "query": s("query") })).await?;
            let q = s("query").to_lowercase();
            let hits: Vec<String> = tools::specs(core, run).into_iter().filter(|t| !CLOSED.contains(&t.name.as_str()) && (found.contains(&format!("- {}:", t.name)) || q.split([' ', ',']).any(|w| w.len() > 3 && t.name.to_lowercase().contains(w)))).take(10).map(|t| format!("{}: {}\n  {}", t.name, clip(&t.description, 160), clip(&t.schema["properties"].to_string(), 500))).collect();
            Ok(json!({ "text": if hits.is_empty() { found } else { hits.join("\n") } }))
        }
        "use" => {
            let (name, args) = (s("tool"), &q["args"]);
            if CLOSED.contains(&name) { bail!("{name} is not available to studio agents") }
            if core.setting("permissions")[name] == "deny" { bail!("the user's settings do not allow {name}") }
            let risk = tools::check(core, name, args)?;
            in_room(core, s("room"), name, args)?;
            let gate = gate(name, risk);
            if gate == Gate::Always || (gate == Gate::Once && !run.granted.contains(name)) {
                let a = agent::ask(core, run, name, args, risk).await;
                core.audit("user", name, risk.name(), if a == 0 { "declined" } else { "approved" }, &args.to_string());
                if a == 0 { bail!("the user did not approve this action; do not retry it, continue without it") }
                if gate == Gate::Once { run.granted.insert(name.into()); }
            }
            core.audit(&run.conv, name, risk.name(), "allowed", &args.to_string());
            let out = tools::exec(core, run, name, args).await?;
            run.images.clear();
            run.show.clear();
            Ok(json!({ "text": clip(&out, 12_000), "workspace": core.workspace }))
        }
        _ => bail!("unknown request"),
    }
}

async fn client(core: Ctx, runs: Arc<Mutex<HashMap<String, Arc<Mutex<Run>>>>>, link: UnixStream) -> Result<()> {
    let (r, mut w) = link.into_split();
    let mut r = BufReader::new(r.take(2_000_000));
    let mut line = String::new();
    r.read_line(&mut line).await?;
    let q: Value = serde_json::from_str(&line)?;
    let room = q["room"].as_str().filter(|r| !r.is_empty() && r.len() < 40 && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).context("room is missing")?;
    std::fs::create_dir_all(core.workspace.join("studio").join(room))?;
    let who = format!("{room}-{}", clip(q["who"].as_str().context("who is missing")?, 60));
    let run = runs.lock().await.entry(who.clone()).or_insert_with(|| Arc::new(Mutex::new(Run { id: format!("studio-{}", crate::core::new_id()), conv: format!("studio-{who}"), cancel: Default::default(), tainted: true, active: Default::default(), images: vec![], show: vec![], granted: Default::default(), only: &[] }))).clone();
    let mut run = run.lock().await;
    run.cancel.store(false, Ordering::Relaxed);
    let cancel = run.cancel.clone();
    let mut rest = [0u8; 1];
    // Nobody is waiting any more: an approval given later must not act.
    let out = tokio::select! { o = answer(&core, &mut run, &q) => o, _ = r.read(&mut rest) => { cancel.store(true, Ordering::Relaxed); return Ok(()) } };
    let out = out.unwrap_or_else(|e| json!({ "error": format!("{e:#}") }));
    Ok(w.write_all(format!("{out}\n").as_bytes()).await?)
}

pub async fn serve(core: Ctx) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let path = Path::new(&dir).join("lunaria-studio.sock");
    if let Err(e) = listen(core, &path).await { eprintln!("studio door: {e:#}") }
}

async fn listen(core: Ctx, path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::create_dir_all(core.workspace.join("studio"));
    let _ = std::fs::remove_file(path);
    let l = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let runs = Arc::default();
    loop {
        let (link, _) = l.accept().await?;
        let (core, runs) = (core.clone(), Arc::clone(&runs));
        tokio::spawn(async move { let _ = client(core, runs, link).await; });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::Core, secrets::Secrets};

    async fn ask(p: &Path, q: Value) -> Value {
        let mut s = UnixStream::connect(p).await.unwrap();
        s.write_all(format!("{q}\n").as_bytes()).await.unwrap();
        let mut t = String::new();
        BufReader::new(s).read_line(&mut t).await.unwrap();
        serde_json::from_str(&t).unwrap()
    }

    #[tokio::test]
    async fn the_door_stays_strict_in_full_mode() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        core.set_setting("autonomy", &json!("full")).unwrap();
        let p = d.path().join("s");
        let (c, q) = (core.clone(), p.clone());
        tokio::spawn(async move { listen(c, &q).await });
        while !p.exists() { tokio::time::sleep(std::time::Duration::from_millis(10)).await }
        let list = ask(&p, json!({ "who": "a", "room": "r1", "what": "list" })).await;
        let list = list["text"].as_str().unwrap();
        assert!(list.contains("artcraft_generate") && list.contains("skill_save") && list.contains("plugin_create") && !list.contains("self_dev") && !list.contains("self_settings"));
        let call = |t: &str, a: Value| json!({ "who": "a", "room": "r1", "what": "use", "tool": t, "args": a });
        let specs = ask(&p, json!({ "who": "a", "room": "r1", "what": "specs" })).await;
        let names: Vec<&str> = specs["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"web_search") && names.contains(&"plugin_create") && !names.iter().any(|n| CLOSED.contains(n) || n.starts_with("file_")), "{names:?}");
        assert_eq!(specs["tools"][0]["schema"]["type"], "object");
        let ring = |who: &str| json!({ "who": who, "room": "r1", "what": "call", "purpose": "x", "address": "stranger@x.it" });
        assert!(ask(&p, ring("a")).await["error"].as_str().unwrap().contains("only HR"));
        assert!(ask(&p, ring("hr")).await["error"].as_str().unwrap().contains("own SIP address"));
        assert!(ask(&p, ring("capo")).await["error"].as_str().unwrap().contains("15 minutes"));
        for t in CLOSED { assert!(ask(&p, call(t, json!({}))).await["error"].is_string(), "{t}"); }
        assert!(ask(&p, call("file_write", json!({ "path": "studio/r1/a.txt", "content": "x" }))).await["text"].is_string());
        let found = ask(&p, json!({ "who": "a", "room": "r1", "what": "find", "query": "artcraft image" })).await;
        assert!(found["text"].as_str().unwrap().contains("aspect_ratio"), "{found}");
        std::fs::create_dir_all(core.workspace.join("studio/r2")).unwrap();
        for a in [json!({ "path": "studio/r2/a.txt", "content": "x" }), json!({ "path": "a.txt", "content": "x" }), json!({ "path": "studio/r1/../r2/a", "content": "x" })] { assert!(ask(&p, call("file_write", a)).await["error"].is_string()); }
        for a in [json!({}), json!({ "path": "studio" }), json!({ "path": "studio/r2" })] { assert!(ask(&p, call("file_list", a)).await["error"].is_string()); }
        let full = core.workspace.join("studio/r2/x.png").to_string_lossy().into_owned();
        assert!(in_room(&core, "r1", "mcp__photocraft__open", &json!({ "a": [{ "file": full }] })).is_err());
        assert!(in_room(&core, "r1", "web_search", &json!({ "query": "come si fa un ponte a r2" })).is_ok());
        let g = |t: &str, a: Value| gate(t, tools::check(&core, t, &a).unwrap());
        assert_eq!(g("artcraft_generate", json!({ "kind": "image", "model": "m", "prompt": "p" })), Gate::Always);
        assert_eq!(g("comms_send", json!({ "channel": "email", "to": "a", "body": "b" })), Gate::Always);
        assert_eq!(g("comms_search", json!({})), Gate::Once);
        assert_eq!(g("web_search", json!({ "query": "x" })), Gate::Free);
        // Money waits for the user; when the agent hangs up, the question disappears and nothing happens.
        let mut s = UnixStream::connect(&p).await.unwrap();
        s.write_all(format!("{}\n", call("artcraft_generate", json!({ "kind": "image", "model": "m", "prompt": "p" }))).as_bytes()).await.unwrap();
        while core.approvals.lock().unwrap().is_empty() { tokio::time::sleep(std::time::Duration::from_millis(10)).await }
        drop(s);
        assert!(ask(&p, call("web_search", json!({}))).await["error"].is_string(), "the agent can go on");
        assert!(core.approvals.lock().unwrap().is_empty(), "the question is withdrawn");
    }
}
