//! The single entry point for the interface. Everything here is done by the user, so no approval is asked.
use crate::{agent, apps, artcraft, automations, blackbox, business, comms, core::{now, Ctx}, dashboards, desktop, files, keys, live, office, phone, plugins, providers, rag, sandbox, selfdev, telegram, tools, whatsapp, work};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

/// Settings the interface may write, so that internal state stays internal.
pub const SETTINGS: [&str; 24] = ["self_access", "autonomy", "permissions", "routing", "providers", "mcp_servers", "file_roots", "embedding", "local_ctx", "max_steps", "search", "email", "telegram", "discord", "whatsapp",
    "sip", "blackbox", "live", "source_dir", "onboarded", "theme", "language", "user_name", "background"];

fn secret_ok(n: &str) -> bool {
    n.len() < 120 && (["email", "telegram", "discord", "brave", "artcraft", "sip"].contains(&n) || n.starts_with("provider:") || n.starts_with("mcp:"))
}

pub async fn dispatch(core: &Ctx, cmd: &str, a: Value) -> Result<Value> {
    let s = |k: &str| a[k].as_str().unwrap_or("");
    let id = || a["id"].as_i64().context("id is missing");
    let text = |r: Result<String>| r.map(Value::String);
    match cmd {
        // ---- state and settings
        "state" => Ok(json!({
            "settings": SETTINGS.iter().map(|k| (k.to_string(), core.setting(k))).collect::<serde_json::Map<_, _>>(),
            "approvals": core.approvals.lock().unwrap().values().map(|v| v.0.clone()).collect::<Vec<_>>(),
            "running": core.q("SELECT id,conv,goal,kind,plan,model,started FROM runs WHERE status='running' ORDER BY started", &[])?,
            "blackbox": blackbox::snapshot(core), "live": live::running(core), "live_available": live::available(core), "sandbox": sandbox::available(),
            "workspace": core.workspace, "data": core.data, "home": dirs::home_dir(), "version": env!("CARGO_PKG_VERSION"),
            "unread": core.one("SELECT COUNT(*) AS n FROM comms WHERE unread=1 AND direction='in'", &[])?.unwrap_or_default()["n"],
            "tools": { "spectacle": tools::which("spectacle").is_some(), "npx": tools::which("npx").is_some(), "parec": tools::which("parec").is_some() },
            "models": core.setting("models"), "restart_pending": selfdev::pending(),
        })),
        "setting_set" => {
            if !SETTINGS.contains(&s("key")) {
                bail!("unknown setting {}", s("key"));
            }
            if ["autonomy", "permissions", "self_access"].contains(&s("key")) {
                core.audit("user", "setting", "write", "changed", &format!("{} = {}", s("key"), a["value"]));
            }
            core.set_setting(s("key"), &a["value"])?;
            match s("key") {
                "sip" => core.phone.wake.notify_one(),
                "whatsapp" => core.whatsapp.wake.notify_one(),
                _ => {}
            }
            Ok(Value::Null)
        }
        "secret_set" => {
            if !secret_ok(s("name")) {
                bail!("unknown credential");
            }
            core.secrets.set(s("name"), s("value").trim())?;
            core.audit("user", "credential", "write", if s("value").trim().is_empty() { "removed" } else { "stored" }, s("name"));
            Ok(Value::Null)
        }
        // Reports only whether a value exists.
        "secrets" => a["names"].as_array().context("names must be a list")?.iter().filter_map(Value::as_str).filter(|n| secret_ok(n))
            .map(|n| Ok((n.to_string(), json!(core.secrets.get(n)?.is_some())))).collect::<Result<serde_json::Map<_, _>>>().map(Value::Object),
        "keys_scan" => { let core = core.clone(); tokio::task::spawn_blocking(move || keys::scan(&core)).await? }
        "keys_import" => {
            let ids: Vec<String> = serde_json::from_value(a["ids"].clone()).context("ids must be a list")?;
            let c = core.clone();
            tokio::task::spawn_blocking(move || keys::import(&c, &ids.iter().map(String::as_str).collect::<Vec<_>>())).await?
        }
        "whatsapp_status" => Ok(whatsapp::status(core)),
        "whatsapp_pair" => whatsapp::pair(core, s("number")).await,
        "whatsapp_unlink" => whatsapp::unlink(core).await.map(|_| Value::Null),
        "phone_status" => Ok(phone::status(core)),
        "telegram_status" => telegram::status(core),
        "telegram_unpair" => telegram::unpair(core).map(|_| Value::Null),
        "apps" => Ok(apps::list(core)),
        "app_install" => text(apps::install(core, s("id")).await),
        "app_remove" => apps::remove(core, s("id")).map(|_| Value::Null),
        "app_open" => apps::launch(core, s("id")).map(|_| Value::Null),
        "restart" => { core.emit("restart", Value::Null); Ok(Value::Null) }
        "models_refresh" => providers::refresh(core).await,
        "model_probe" => providers::probe(core, s("key")).await,
        "live_models" => Ok(json!(live::models(core).await?.into_iter().map(|m| m.0).collect::<Vec<_>>())),

        // ---- conversation
        "messages" => {
            let conv = if s("conv").is_empty() { "main" } else { s("conv") };
            let before = a["before"].as_i64().unwrap_or(i64::MAX);
            Ok(json!(core.q("SELECT * FROM (SELECT id,run_id,role,content,images,tool_calls,tool_call_id,tool_name,created FROM messages WHERE conv=? AND id<? AND role!='summary' ORDER BY id DESC LIMIT 80) ORDER BY id", &[&conv, &before])?))
        }
        "send" => {
            let (t, images) = (s("text").trim().to_string(), serde_json::from_value::<Vec<String>>(a["images"].clone()).unwrap_or_default());
            if t.is_empty() && images.is_empty() {
                bail!("write a message first");
            }
            if images.len() > 6 || images.iter().any(|i| !i.starts_with("data:image/") || i.len() > 14_000_000) {
                bail!("attach up to 6 images of 10 MB each");
            }
            let core = core.clone();
            // Failures are stored on the run and shown there.
            tokio::spawn(async move { let _ = agent::run(&core, agent::Request { conv: "main".into(), text: t, images, kind: "chat".into(), ..Default::default() }).await; });
            Ok(Value::Null)
        }
        "stop" => {
            for (k, c) in core.running.lock().unwrap().iter() {
                if s("id").is_empty() || s("id") == k {
                    c.store(true, Ordering::Relaxed);
                }
            }
            Ok(Value::Null)
        }
        "approve" => {
            let (_, tx) = core.approvals.lock().unwrap().remove(s("id")).context("this request is no longer open")?;
            let _ = tx.send(a["answer"].as_u64().unwrap_or(0).min(2) as u8);
            Ok(Value::Null)
        }
        "runs" => Ok(json!(core.q("SELECT id,conv,goal,kind,status,model,error,tokens_in,tokens_out,cost,started,ended FROM runs ORDER BY started DESC LIMIT 100", &[])?)),
        "run" => {
            let mut r = core.one("SELECT * FROM runs WHERE id=?", &[&s("id")])?.context("no such run")?;
            r["steps"] = json!(core.q("SELECT name,input,output,status,ms,ts FROM steps WHERE run_id=? ORDER BY id", &[&s("id")])?);
            Ok(r)
        }
        "run_resume" => {
            let r = core.one("SELECT id,conv,goal,kind,status FROM runs WHERE id=?", &[&s("id")])?.context("no such run")?;
            if !["interrupted", "failed", "cancelled"].contains(&r["status"].as_str().unwrap_or("")) {
                bail!("only a stopped run can continue");
            }
            if let Some((conv, b)) = r["conv"].as_str().and_then(|c| Some((c, business::of_run(c)?))) {
                if conv == business::home(b) {
                    return business::talk(core, b, "", Some(s("id").into())).map(|_| Value::Null);
                }
                business::work_on(core, b)?;
                core.exec("UPDATE runs SET status='cancelled' WHERE id=?", &[&s("id")])?;
                return Ok(Value::Null);
            }
            let t = move |k: &str| r[k].as_str().unwrap_or("").to_string();
            let core = core.clone();
            tokio::spawn(async move {
                let conv = t("conv");
                let out = agent::run(&core, agent::Request { conv: conv.clone(), kind: t("kind"), resume: Some(t("id")), ..Default::default() }).await;
                if conv != "main" {
                    agent::report(&core, &conv, &crate::core::clip(&t("goal"), 60), out);
                }
            });
            Ok(Value::Null)
        }
        "background" => Ok(json!(agent::spawn_background(core, s("title"), s("text").into(), "background"))),

        // ---- tasks, calendar, contacts
        "tasks" => Ok(json!(core.q("SELECT t.*, b.name AS business, c.name AS contact FROM tasks t LEFT JOIN businesses b ON b.id=t.business_id LEFT JOIN contacts c ON c.id=t.contact_id ORDER BY t.status='done', t.due IS NULL, t.due, t.priority, t.id DESC LIMIT 500", &[])?)),
        "events" => Ok(json!(core.q("SELECT * FROM events WHERE ends>=? AND starts<? ORDER BY starts", &[&a["from"].as_i64().unwrap_or(0), &a["to"].as_i64().unwrap_or(i64::MAX)])?)),
        "contacts" => {
            let mut v = core.q("SELECT * FROM contacts ORDER BY name COLLATE NOCASE", &[])?;
            for c in &mut v {
                c["handles"] = json!(core.q("SELECT channel,address FROM contact_handles WHERE contact_id=?", &[&c["id"].as_i64()])?);
            }
            Ok(json!(v))
        }
        "contact_save" => {
            // The form holds every address, so ones removed there must go.
            if let Some(id) = a["id"].as_i64() {
                core.exec("DELETE FROM contact_handles WHERE contact_id=?", &[&id])?;
            }
            text(work::tool(core, cmd, &a))
        }
        "task_save" | "event_save" => text(work::tool(core, cmd, &a)),
        "delete" => text(work::delete(core, s("table"), id()?)),

        // ---- files
        "files" => {
            let p = files::resolve(core, if s("path").is_empty() { "." } else { s("path") })?;
            Ok(json!({ "path": p, "parent": p.parent().filter(|x| files::resolve(core, &x.to_string_lossy()).is_ok()), "items": files::list(&p)? }))
        }
        "file_read" => text(rag::read_document(&files::resolve(core, s("path"))?)),
        "file_write" | "file_move" | "file_delete" => text(files::tool(core, cmd, &a)),
        "file_index" => rag::index(core, &files::resolve(core, s("path"))?).await,
        "file_open" => text(desktop::open(core, s("path"))),
        "docs" => Ok(json!(core.q("SELECT path,chunks,indexed FROM docs ORDER BY path", &[])?)),
        "knowledge_search" => Ok(json!(rag::search_files(core, s("query"), 12).await?)),

        // ---- messages from other people
        "comms" => {
            let q = format!("%{}%", s("query"));
            Ok(json!(core.q("SELECT m.id,m.channel,m.thread,m.sender,m.recipient,m.subject,substr(m.body,1,160) AS preview,m.direction,m.status,m.unread,m.ts,c.name AS contact,
                (SELECT COUNT(*) FROM comms x WHERE x.channel=m.channel AND x.thread=m.thread AND x.direction='in' AND x.unread=1) AS unread_count
                FROM comms m LEFT JOIN contacts c ON c.id=m.contact_id WHERE m.id IN(SELECT id FROM (SELECT id, ROW_NUMBER() OVER (PARTITION BY channel,thread ORDER BY ts DESC, id DESC) AS n FROM comms
                WHERE (?1='' OR channel=?1) AND (subject LIKE ?2 OR body LIKE ?2 OR sender LIKE ?2 OR recipient LIKE ?2)) WHERE n=1) ORDER BY m.ts DESC LIMIT 200", &[&s("channel"), &q])?))
        }
        "thread" => {
            core.exec("UPDATE comms SET unread=0 WHERE channel=? AND thread=? AND unread=1", &[&s("channel"), &s("thread")])?;
            Ok(json!(core.q("SELECT * FROM (SELECT * FROM comms WHERE channel=? AND thread=? ORDER BY ts DESC LIMIT 100) ORDER BY ts", &[&s("channel"), &s("thread")])?))
        }
        "comms_sync" => Ok(comms::sync(core).await),
        "comms_send" | "comms_draft" | "call_start" | "call_control" => text(comms::tool(core, cmd, &a).await),
        "comms_status" => Ok(core.setting("_sync")),
        "draft_delete" => {
            core.exec("DELETE FROM comms WHERE id=? AND direction='draft'", &[&id()?])?;
            core.changed("comms");
            Ok(Value::Null)
        }

        // ---- business
        "businesses" => Ok(json!(core.q("SELECT b.*, (SELECT COUNT(*) FROM facts f WHERE f.business_id=b.id AND status='verified') AS verified, (SELECT COUNT(*) FROM facts f WHERE f.business_id=b.id AND status='estimate') AS estimates,
            (SELECT COUNT(*) FROM tasks t WHERE t.business_id=b.id AND status!='done') AS open_tasks FROM businesses b ORDER BY b.id DESC", &[])?)),
        "business" => business::detail(core, id()?),
        "business_generate" => text(business::generate(core, s("hint"), a["auto"] == true)),
        "business_money" => business::record(core, id()?, s("kind"), a["amount"].as_f64().unwrap_or(0.0), s("what"), true).map(|_| Value::Null),
        "business_money_confirm" => business::confirm(core, id()?).map(|_| Value::Null),
        "business_browser" => crate::browser::show(core).map(|_| Value::Null),
        "business_next" => business::work_on(core, id()?).map(|_| Value::Null),
        "business_talk" => business::talk(core, id()?, s("text"), None).map(|_| Value::Null),
        "business_auto" => business::auto(core, id()?, a["on"] == true).map(|_| Value::Null),
        "business_save" | "milestone_save" | "kpi_record" | "financial_model" => text(business::tool(core, cmd, &a)),

        // ---- dashboards
        "dashboards" => Ok(json!(core.q("SELECT d.id,d.name,d.business_id,d.updated,b.name AS business FROM dashboards d LEFT JOIN businesses b ON b.id=d.business_id ORDER BY d.name", &[])?)),
        "dashboard" => dashboards::open(core, id()?),
        "dashboard_save" => text(dashboards::save(core, &a)),
        "widget_data" => dashboards::data(core, a["business_id"].as_i64(), &a["source"], a["days"].as_i64().unwrap_or(0)),

        // ---- memory
        "memories" => match s("query") {
            "" => Ok(json!(core.q("SELECT id,kind,content,source,importance,created FROM memories ORDER BY id DESC LIMIT 500", &[])?)),
            q => Ok(json!(rag::search_memories(core, q, 50).await?)),
        },
        "memory_save" => {
            if s("content").trim().is_empty() {
                bail!("write something to remember");
            }
            let m = rag::save_memory(core, if s("kind").is_empty() { "fact" } else { s("kind") }, s("content").trim(), "added by the user", a["importance"].as_i64().unwrap_or(3)).await?;
            core.changed("memories");
            Ok(json!(m))
        }

        // ---- automations
        "automations" => Ok(json!(core.q("SELECT * FROM automations ORDER BY name", &[])?)),
        "automation_save" => text(automations::save(core, &a)),
        "automation_run" => {
            let x = core.one("SELECT * FROM automations WHERE id=?", &[&id()?])?.context("no such automation")?;
            if x["last_status"] == "running" {
                bail!("this automation is already running");
            }
            automations::start(core, &x, None);
            Ok(Value::Null)
        }

        // ---- tools
        "tools" => Ok(json!(tools::catalog(core))),
        "mcp_status" => Ok(core.mcp.status()),
        "mcp_connect" => {
            let cfg = core.setting("mcp_servers").as_array().and_then(|v| v.iter().find(|x| x["name"] == a["name"]).cloned()).context("no such server")?;
            let n = core.mcp.connect(core, &cfg).await?;
            core.audit("user", "mcp", "exec", "connected", s("name"));
            core.changed("tools");
            Ok(json!(n))
        }
        "mcp_disconnect" => {
            core.mcp.disconnect(s("name"));
            core.changed("tools");
            Ok(Value::Null)
        }
        "plugins" => Ok(plugins::list(core)),
        "plugin_enable" => {
            plugins::enable(core, s("name"), a["on"] == true)?;
            core.audit("user", "plugin", "exec", if a["on"] == true { "enabled" } else { "disabled" }, s("name"));
            Ok(Value::Null)
        }
        "skills" => Ok(plugins::skills(core).into_iter().map(|(n, d)| json!({ "name": n, "description": d })).collect()),
        "skill_read" => text(plugins::skill_read(core, s("name"))),
        "skill_save" => text(plugins::skill_save(core, s("name"), s("description"), s("instructions"))),
        "artcraft_status" => text(artcraft::status(core, s("job")).await),
        "audit" => Ok(json!(core.q("SELECT * FROM audit ORDER BY id DESC LIMIT 300", &[])?)),
        "usage" => Ok(json!(core.q("SELECT model, COUNT(*) AS runs, SUM(tokens_in) AS tokens_in, SUM(tokens_out) AS tokens_out, SUM(cost) AS cost FROM runs WHERE started>? AND model IS NOT NULL GROUP BY model ORDER BY cost DESC", &[&(now() - 30 * 86400)])?)),

        // ---- voice
        "blackbox_start" => blackbox::start(core).map(|_| Value::Null),
        "blackbox_stop" => { blackbox::stop(core); Ok(Value::Null) }
        "blackbox_clear" => { blackbox::clear(core); Ok(Value::Null) }
        "microphones" => Ok(json!(crate::audio::devices().await?)),
        "speech_download" => blackbox::download(core, s("size")).await.map(|_| Value::Null),
        "clip" => blackbox::make_clip(core, a["seconds"].as_f64().unwrap_or(30.0)).await,
        "clips" => {
            let q = format!("%{}%", s("query"));
            Ok(json!(core.q("SELECT * FROM clips WHERE transcript LIKE ?1 OR analysis LIKE ?1 ORDER BY id DESC LIMIT 100", &[&q])?))
        }
        "live_start" => live::start(core, a["with_history"] == true).map(|_| Value::Null),
        "live_stop" => { live::stop(core); Ok(Value::Null) }
        // ---- The Office
        "office" => office::view(core).await,
        "office_brief" => text(office::brief(a["room"].as_u64().context("room is missing")?, s("who")).await),
        "office_ask" => text(office::ask(a["room"].as_u64().context("room is missing")?, s("who"), s("text")).await),
        "office_order" => text(office::order(a["room"].as_u64().context("room is missing")?, s("who"), s("text")).await),
        "office_key" => {
            let room = a["room"].as_u64().context("room is missing")?;
            office::key(room, s("service"), s("value").trim()).await?;
            core.audit("user", "credential", "write", if s("value").trim().is_empty() { "removed" } else { "stored" }, &format!("office room {room}, {}", s("service")));
            Ok(Value::Null)
        }
        "office_call" => {
            let (core, room, who) = (core.clone(), a["room"].as_u64().context("room is missing")?, s("who").to_string());
            tokio::spawn(async move { if let Err(e) = office::call(&core, room, &who).await { core.notify("The Office", &format!("{e:#}")); } });
            Ok(Value::Null)
        }
        _ => bail!("unknown command {cmd}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::Core, secrets::Secrets};

    #[tokio::test]
    async fn every_view_loads_on_a_new_profile() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        for c in ["state", "messages", "runs", "tasks", "events", "contacts", "files", "docs", "comms", "comms_status", "businesses", "dashboards", "memories", "automations", "tools", "mcp_status", "plugins", "skills", "audit", "usage", "clips", "apps", "telegram_status"] {
            dispatch(&core, c, json!({})).await.unwrap_or_else(|e| panic!("{c}: {e:#}"));
        }
    }

    #[tokio::test]
    async fn boundaries() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        let call = |c: &'static str, a: Value| { let core = core.clone(); async move { dispatch(&core, c, a).await } };
        assert!(call("setting_set", json!({ "key": "_selfdev_tested", "value": 1 })).await.is_err());
        assert!(call("file_read", json!({ "path": "/etc/passwd" })).await.is_err());
        assert!(call("delete", json!({ "table": "audit", "id": 1 })).await.is_err());
        assert!(call("secret_set", json!({ "name": "other", "value": "x" })).await.is_err());
        call("secret_set", json!({ "name": "provider:gemini", "value": "topsecret" })).await.unwrap();
        assert_eq!(call("secrets", json!({ "names": ["provider:gemini", "email"] })).await.unwrap(), json!({ "provider:gemini": true, "email": false }));
        for c in ["state", "audit"] {
            assert!(!call(c, json!({})).await.unwrap().to_string().contains("topsecret"), "{c} must not reveal credentials");
        }
        assert!(call("clip", json!({})).await.is_err() && call("approve", json!({ "id": "x" })).await.is_err());
    }
}
