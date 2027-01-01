//! Shared application state: database, events, approvals and settings.
use crate::{blackbox::BlackBox, mcp::McpHub, secrets::Secrets};
use anyhow::{Context, Result};
use rusqlite::{types::ValueRef, Connection, ToSql};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc, Mutex},
};
use tokio::sync::{broadcast, oneshot};

pub type Ctx = Arc<Core>;

pub struct Core {
    pub db: Mutex<Connection>,
    pub http: reqwest::Client,
    pub events: broadcast::Sender<Value>,
    pub data: PathBuf,
    pub workspace: PathBuf,
    pub secrets: Secrets,
    pub approvals: Mutex<HashMap<String, (Value, oneshot::Sender<u8>)>>,
    pub running: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub conversation: tokio::sync::Mutex<()>,
    pub mcp: McpHub,
    pub blackbox: BlackBox,
    pub remote: crate::remote::Remote,
    pub phone: crate::phone::Phone,
    pub whatsapp: crate::whatsapp::Link,
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}
pub fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{cut}… [truncated, {} characters total]", s.chars().count())
}

impl Core {
    pub fn open(data: &Path, workspace: &Path, secrets: Secrets) -> Result<Ctx> {
        std::fs::create_dir_all(data).context("creating data folder")?;
        std::fs::create_dir_all(workspace).context("creating workspace folder")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(data, std::fs::Permissions::from_mode(0o700))?;
        }
        let conn = Connection::open(data.join("velatura.db"))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")?;
        conn.execute_batch(include_str!("schema.sql"))?;
        // Columns added later; the statements above do not touch a table that exists.
        for c in ["auto", "auto_next", "auto_fails"] {
            if conn.query_row("SELECT 1 FROM pragma_table_info('businesses') WHERE name=?", [c], |_| Ok(())).is_err() {
                conn.execute_batch(&format!("ALTER TABLE businesses ADD COLUMN {c} INTEGER NOT NULL DEFAULT 0"))?;
            }
        }
        let core = Arc::new(Core {
            db: Mutex::new(conn),
            http: reqwest::Client::builder()
                .user_agent("Lunaria/0.1")
                .connect_timeout(std::time::Duration::from_secs(15))
                .read_timeout(std::time::Duration::from_secs(600))
                .build()?,
            events: broadcast::channel(1024).0,
            data: data.canonicalize()?,
            workspace: workspace.canonicalize()?,
            secrets,
            approvals: Default::default(),
            running: Default::default(),
            conversation: Default::default(),
            mcp: Default::default(),
            blackbox: Default::default(),
            remote: Default::default(),
            phone: Default::default(),
            whatsapp: Default::default(),
        });
        // A run still marked running belongs to a process that died; it can be resumed from its last checkpoint.
        core.exec("UPDATE runs SET status='interrupted' WHERE status='running'", &[])?;
        Ok(core)
    }

    pub fn q(&self, sql: &str, args: &[&dyn ToSql]) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut st = db.prepare_cached(sql)?;
        let cols: Vec<String> = st.column_names().into_iter().map(str::to_string).collect();
        let rows = st.query_map(args, |r| {
            let mut m = Map::new();
            for (i, c) in cols.iter().enumerate() {
                let v = match r.get_ref(i)? {
                    ValueRef::Null | ValueRef::Blob(_) => Value::Null,
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(f) => json!(f),
                    ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                };
                m.insert(c.clone(), v);
            }
            Ok(Value::Object(m))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn one(&self, sql: &str, args: &[&dyn ToSql]) -> Result<Option<Value>> {
        Ok(self.q(sql, args)?.into_iter().next())
    }
    pub fn exec(&self, sql: &str, args: &[&dyn ToSql]) -> Result<usize> {
        Ok(self.db.lock().unwrap().prepare_cached(sql)?.execute(args)?)
    }

    pub fn setting(&self, key: &str) -> Value {
        self.one("SELECT value FROM settings WHERE key=?", &[&key])
            .ok()
            .flatten()
            .and_then(|r| serde_json::from_str(r["value"].as_str()?).ok())
            .unwrap_or_else(|| default_setting(key))
    }
    pub fn set_setting(&self, key: &str, value: &Value) -> Result<()> {
        self.exec(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
            &[&key, &value.to_string()],
        )?;
        self.emit("settings", json!({ "key": key }));
        Ok(())
    }

    pub fn emit(&self, kind: &str, data: Value) {
        let _ = self.events.send(json!({ "kind": kind, "data": data }));
    }
    /// Tells the UI that rows of `table` changed, so open views reload.
    pub fn changed(&self, table: &str) {
        self.emit("changed", json!(table));
    }
    pub fn notify(&self, title: &str, body: &str) {
        self.emit("notify", json!({ "title": title, "body": clip(body, 300) }));
    }

    pub fn audit(&self, actor: &str, action: &str, risk: &str, decision: &str, detail: &str) {
        let r = self.exec(
            "INSERT INTO audit(ts,actor,action,risk,decision,detail) VALUES(?,?,?,?,?,?)",
            &[&now(), &actor, &action, &risk, &decision, &clip(detail, 2000)],
        );
        if let Err(e) = r {
            eprintln!("audit write failed: {e}");
        }
    }
}

pub fn default_setting(key: &str) -> Value {
    match key {
        "autonomy" => json!("balanced"),
        "permissions" => json!({}),
        "routing" => json!({ "mode": "auto", "pinned": null, "privacy": "any", "priority": "balanced", "by_kind": {} }),
        "providers" => crate::providers::default_providers(),
        "models" | "mcp_servers" | "file_roots" => json!([]),
        "embedding" => json!({ "provider": "", "model": "" }),
        "local_ctx" => json!(16384),
        "max_steps" => json!(40),
        "search" => json!({ "engine": "duckduckgo", "url": "" }),
        "email" => json!({ "enabled": false, "address": "", "imap_host": "", "imap_port": 993, "smtp_host": "", "smtp_port": 465 }),
        "telegram" => json!({ "enabled": false, "app": true, "notify": true }),
        "discord" => json!({ "enabled": false, "channels": "" }),
        "whatsapp" => json!({ "enabled": false }),
        "sip" => json!({ "enabled": false, "address": "", "owner": "" }),
        "blackbox" => json!({ "segment_seconds": 60, "segments": 5, "rate": 16000, "device": "", "wake_enabled": false,
            "wake_phrase": "hey lunaria", "transcribe": false, "preroll_seconds": 30, "vad_threshold": 0.015, "language": "", "model": "base" }),
        "live" => json!({ "model": "gemini-3.8-live", "voice": "Kore", "half_duplex": true }),
        "source_dir" => json!(""),
        "self_access" => json!("guarded"),
        "onboarded" => json!(false),
        "theme" => json!("system"),
        "language" => json!(""),
        "user_name" => json!(""),
        _ => Value::Null,
    }
}
