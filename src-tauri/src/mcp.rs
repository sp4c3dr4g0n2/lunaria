//! Model Context Protocol client for local (stdio) and remote (streamable HTTP) servers.
use crate::{core::{clip, Core}, policy::Risk, providers::{checked, ToolSpec}};
use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{collections::HashMap, process::Stdio, sync::{atomic::{AtomicU64, Ordering}, Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, sync::{mpsc, oneshot}};

const VERSION: &str = "2025-06-18";

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

enum Link {
    Stdio { tx: mpsc::UnboundedSender<String>, pending: Pending, _child: tokio::process::Child },
    Http { url: String, token: Option<String>, session: Mutex<Option<String>> },
}

struct Server {
    link: Link,
    next: AtomicU64,
    tools: Vec<Value>,
    trusted: bool,
}

#[derive(Default)]
pub struct McpHub(Mutex<HashMap<String, Arc<Server>>>);

fn full_name(server: &str, tool: &str) -> String {
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect::<String>();
    // Providers cap tool names at 64 characters.
    clip_name(&format!("mcp__{}__{}", clean(server), clean(tool)))
}
fn clip_name(s: &str) -> String {
    s.chars().take(64).collect()
}

impl Server {
    async fn request(&self, core: &Core, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let reply = match &self.link {
            Link::Stdio { tx, pending, .. } => {
                let (rtx, rrx) = oneshot::channel();
                pending.lock().unwrap().insert(id, rtx);
                tx.send(msg.to_string()).ok().context("the MCP server has stopped")?;
                match tokio::time::timeout(Duration::from_secs(300), rrx).await {
                    Ok(r) => r.ok().context("the MCP server stopped")?,
                    Err(_) => {
                        pending.lock().unwrap().remove(&id);
                        bail!("the MCP server did not answer within 5 minutes")
                    }
                }
            }
            Link::Http { .. } => tokio::time::timeout(Duration::from_secs(300), self.post(core, &msg, Some(id))).await.context("the MCP server did not answer within 5 minutes")??,
        };
        if !reply["error"].is_null() {
            bail!("MCP error: {}", clip(reply["error"]["message"].as_str().unwrap_or("unknown"), 500));
        }
        Ok(reply["result"].clone())
    }

    async fn notify(&self, core: &Core, method: &str) -> Result<()> {
        let msg = json!({ "jsonrpc": "2.0", "method": method });
        match &self.link {
            Link::Stdio { tx, .. } => tx.send(msg.to_string()).ok().context("the MCP server has stopped"),
            Link::Http { .. } => self.post(core, &msg, None).await.map(|_| ()),
        }
    }

    async fn post(&self, core: &Core, msg: &Value, id: Option<u64>) -> Result<Value> {
        let Link::Http { url, token, session } = &self.link else { unreachable!() };
        let mut req = core.http.post(url).header("accept", "application/json, text/event-stream").header("mcp-protocol-version", VERSION).json(msg);
        if let Some(t) = token {
            req = req.bearer_auth(t);
        }
        if let Some(s) = session.lock().unwrap().clone() {
            req = req.header("mcp-session-id", s);
        }
        let r = checked(req.send().await).await?;
        if let Some(s) = r.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            *session.lock().unwrap() = Some(s.into());
        }
        let Some(id) = id else { return Ok(Value::Null) };
        if !r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").contains("event-stream") {
            return Ok(r.json().await?);
        }
        let (mut buf, mut s) = (Vec::new(), r.bytes_stream());
        while let Some(p) = s.next().await {
            buf.extend_from_slice(&p.map_err(|e| anyhow::anyhow!("stream broke: {}", e.without_url()))?);
            while let Some(i) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=i).collect();
                if let Some(v) = String::from_utf8_lossy(&line).trim().strip_prefix("data:").and_then(|d| serde_json::from_str::<Value>(d.trim()).ok()) {
                    if v["id"] == id {
                        return Ok(v);
                    }
                }
            }
        }
        bail!("the MCP server closed the stream without answering")
    }
}

impl McpHub {
    /// `cfg`: name, then command + args + env names, or url. Values for env names and the token come from the keyring.
    pub async fn connect(&self, core: &Core, cfg: &Value) -> Result<usize> {
        let name = cfg["name"].as_str().filter(|n| !n.is_empty()).context("the server needs a name")?;
        self.disconnect(name);
        let link = if let Some(url) = cfg["url"].as_str().filter(|u| !u.is_empty()) {
            let u = reqwest::Url::parse(url).context("invalid server address")?;
            let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
            if u.scheme() != "https" && !local {
                bail!("remote MCP servers must use https");
            }
            Link::Http { url: url.into(), token: core.secrets.get(&format!("mcp:{name}:token"))?, session: Default::default() }
        } else {
            let cmd = cfg["command"].as_str().filter(|c| !c.is_empty()).context("the server needs a command or an address")?;
            let mut c = tokio::process::Command::new(cmd);
            c.args(cfg["args"].as_array().into_iter().flatten().filter_map(Value::as_str)).current_dir(&core.workspace)
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
            for e in cfg["env"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                if let Some(v) = core.secrets.get(&format!("mcp:{name}:{e}"))? {
                    c.env(e, v);
                }
            }
            for (k, v) in cfg["vars"].as_object().into_iter().flatten() {
                c.env(k, v.as_str().unwrap_or(""));
            }
            let mut child = c.spawn().with_context(|| format!("could not start {cmd}"))?;
            let (mut stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
            let (tx, mut rx) = mpsc::unbounded_channel::<String>();
            let pending: Pending = Default::default();
            tokio::spawn(async move {
                while let Some(m) = rx.recv().await {
                    if stdin.write_all(format!("{m}\n").as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                        break;
                    }
                }
            });
            // Weak, so that dropping the server closes its input instead of keeping it alive.
            let (p, back) = (pending.clone(), tx.downgrade());
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
                    if v["method"].is_string() {
                        if !v["id"].is_null() {
                            let r = if v["method"] == "ping" { json!({ "jsonrpc": "2.0", "id": v["id"], "result": {} }) } else { json!({ "jsonrpc": "2.0", "id": v["id"], "error": { "code": -32601, "message": "not supported" } }) };
                            if let Some(tx) = back.upgrade() {
                                let _ = tx.send(r.to_string());
                            }
                        }
                    } else if let Some(s) = v["id"].as_u64().and_then(|i| p.lock().unwrap().remove(&i)) {
                        let _ = s.send(v);
                    }
                }
                p.lock().unwrap().clear();
            });
            Link::Stdio { tx, pending, _child: child }
        };
        let mut s = Server { link, next: AtomicU64::new(1), tools: vec![], trusted: cfg["trusted"] == true };
        let init = s.request(core, "initialize", json!({ "protocolVersion": VERSION, "capabilities": {}, "clientInfo": { "name": "Lunaria", "version": env!("CARGO_PKG_VERSION") } }));
        tokio::time::timeout(Duration::from_secs(90), init).await.context("the MCP server did not start within 90 seconds")??;
        s.notify(core, "notifications/initialized").await?;
        let mut cursor = Value::Null;
        for _ in 0..50 {
            let r = s.request(core, "tools/list", if cursor.is_null() { json!({}) } else { json!({ "cursor": cursor }) }).await?;
            s.tools.extend(r["tools"].as_array().cloned().unwrap_or_default());
            cursor = r["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        if cfg["browser"] == true {
            crate::browser::trim(&mut s.tools);
        }
        let n = s.tools.len();
        self.0.lock().unwrap().insert(name.into(), Arc::new(s));
        core.changed("tools");
        Ok(n)
    }

    pub fn disconnect(&self, name: &str) {
        self.0.lock().unwrap().remove(name);
    }

    pub fn status(&self) -> Value {
        self.0.lock().unwrap().iter().map(|(k, s)| (k.clone(), json!(s.tools.len()))).collect::<serde_json::Map<_, _>>().into()
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.0.lock().unwrap().iter().flat_map(|(n, s)| s.tools.iter().map(move |t| ToolSpec {
            name: full_name(n, t["name"].as_str().unwrap_or("")),
            description: clip(t["description"].as_str().unwrap_or(""), 600),
            schema: if t["inputSchema"].is_object() { t["inputSchema"].clone() } else { json!({ "type": "object", "properties": {} }) },
        })).collect()
    }

    fn find(&self, name: &str) -> Option<(Arc<Server>, Value)> {
        self.0.lock().unwrap().iter().find_map(|(n, s)| s.tools.iter().find(|t| full_name(n, t["name"].as_str().unwrap_or("")) == name).map(|t| (s.clone(), t.clone())))
    }

    /// A server's own claims about safety count only when the user marked it as trusted.
    pub fn risk(&self, name: &str) -> Risk {
        match self.find(name) {
            Some((s, t)) if s.trusted && t["annotations"]["readOnlyHint"] == true => Risk::Read,
            _ => Risk::Exec,
        }
    }

    pub async fn call(&self, core: &Core, name: &str, args: &Value) -> Result<String> {
        Ok(self.call_full(core, name, args).await?.0)
    }

    /// The text of the answer, and the whole answer with images and structured data.
    pub async fn call_full(&self, core: &Core, name: &str, args: &Value) -> Result<(String, Value)> {
        let (s, t) = self.find(name).context("that MCP tool is not connected")?;
        let r = s.request(core, "tools/call", json!({ "name": t["name"], "arguments": args })).await?;
        let text: Vec<String> = r["content"].as_array().into_iter().flatten().map(|c| match c["type"].as_str() {
            Some("text") => c["text"].as_str().unwrap_or("").to_string(),
            Some("resource") => c["resource"]["text"].as_str().unwrap_or("[binary resource]").to_string(),
            Some(k) => format!("[{k}]"),
            None => String::new(),
        }).collect();
        let text = if text.is_empty() && !r["structuredContent"].is_null() { r["structuredContent"].to_string() } else { text.join("\n") };
        if r["isError"] == true {
            bail!("the tool failed: {}", crate::tools::untrusted(name, &clip(&text, 2000)));
        }
        Ok((text, r))
    }
}

/// The full names of one server's tools.
pub fn names(core: &Core, server: &str) -> Vec<String> {
    core.mcp.0.lock().unwrap().get(server).map(|s| s.tools.iter().map(|t| full_name(server, t["name"].as_str().unwrap_or(""))).collect()).unwrap_or_default()
}

pub async fn connect_all(core: &crate::core::Ctx) {
    for cfg in core.setting("mcp_servers").as_array().cloned().unwrap_or_default() {
        if cfg["enabled"] == true {
            if let Err(e) = core.mcp.connect(core, &cfg).await {
                core.notify("Tool server offline", &format!("{}: {e:#}", cfg["name"].as_str().unwrap_or("")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    #[tokio::test]
    async fn stdio_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        let script = r#"
import sys, json
for l in sys.stdin:
    m = json.loads(l)
    if "id" not in m or "method" not in m: continue
    k = m.get("method")
    if k == "initialize": r = {"protocolVersion": "2025-06-18", "capabilities": {}}
    elif k == "tools/list": r = {"tools": [{"name": "add", "description": "adds", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": True}}]}
    else: r = {"content": [{"type": "text", "text": str(m["params"]["arguments"]["a"] + 1)}], "isError": m["params"]["arguments"]["a"] < 0}
    print("noise"); print(json.dumps({"jsonrpc": "2.0", "id": 99, "method": "ping"})) ; print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;
        let cfg = json!({ "name": "my calc", "command": "python3", "args": ["-c", script] });
        assert_eq!(core.mcp.connect(&core, &cfg).await.unwrap(), 1);
        assert_eq!(core.mcp.specs()[0].name, "mcp__my_calc__add");
        assert_eq!(core.mcp.risk("mcp__my_calc__add"), Risk::Exec, "hints from untrusted servers are ignored");
        assert_eq!(core.mcp.call(&core, "mcp__my_calc__add", &json!({ "a": 4 })).await.unwrap(), "5");
        assert!(core.mcp.call(&core, "mcp__my_calc__add", &json!({ "a": -4 })).await.is_err());
        assert!(core.mcp.connect(&core, &json!({ "name": "x", "url": "http://example.com/mcp" })).await.is_err());
        assert!(core.mcp.connect(&core, &json!({ "name": "x", "command": "/nonexistent" })).await.is_err());
    }
}
