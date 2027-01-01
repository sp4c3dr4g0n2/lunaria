//! One chat interface over Ollama, Anthropic and every OpenAI-compatible service, plus model discovery and routing.
use crate::core::{clip, Core};
use anyhow::{anyhow, bail, Context, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use base64::Engine;
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Value,
    /// Provider data that must be echoed back (Gemini thought signatures).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub extra: Value,
}

#[derive(Clone, Debug, Default)]
pub struct Msg {
    pub role: String,
    pub content: String,
    /// `data:image/...;base64,` URLs.
    pub images: Vec<String>,
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: String,
    pub tool_name: String,
}

#[derive(Clone, Debug)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Default)]
pub struct Reply {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub stop: String,
}

/// Capabilities are `None` when the provider does not report them.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Model {
    pub provider: String,
    pub id: String,
    pub context: Option<i64>,
    pub max_output: Option<i64>,
    pub tools: Option<bool>,
    pub vision: Option<bool>,
    pub embeddings: Option<bool>,
    pub effort: Option<bool>,
    /// USD per million tokens.
    pub price_in: Option<f64>,
    pub price_out: Option<f64>,
    pub local: bool,
    pub size_gb: Option<f64>,
    /// Smoothed seconds per reply, measured on this machine.
    pub latency: Option<f64>,
}

impl Model {
    pub fn key(&self) -> String {
        format!("{}/{}", self.provider, self.id)
    }
}

#[derive(Debug)]
pub struct ProviderError {
    pub status: Option<u16>,
    pub message: String,
    pub retry_after: Option<u64>,
}
impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.status {
            Some(s) => write!(f, "HTTP {s}: {}", self.message),
            None => write!(f, "{}", self.message),
        }
    }
}
impl std::error::Error for ProviderError {}
impl ProviderError {
    pub fn retryable(&self) -> bool {
        self.status.is_none_or(|s| matches!(s, 408 | 409 | 429 | 500..=599))
    }
    pub fn too_long(&self) -> bool {
        let m = self.message.to_lowercase();
        self.status == Some(413) || (self.status == Some(400) && (m.contains("context") || m.contains("too long")) && (m.contains("length") || m.contains("long") || m.contains("exceed")))
    }
}

pub fn default_providers() -> Value {
    json!([
        { "id": "ollama", "name": "Ollama (local)", "kind": "ollama", "url": "http://localhost:11434", "enabled": true, "local": true },
        { "id": "gemini", "name": "Google Gemini", "kind": "openai", "url": "https://generativelanguage.googleapis.com/v1beta/openai", "enabled": false },
        { "id": "anthropic", "name": "Anthropic", "kind": "anthropic", "url": "https://api.anthropic.com", "enabled": false },
        { "id": "nvidia", "name": "NVIDIA NIM", "kind": "openai", "url": "https://integrate.api.nvidia.com/v1", "enabled": false },
        { "id": "openrouter", "name": "OpenRouter", "kind": "openai", "url": "https://openrouter.ai/api/v1", "enabled": false },
        { "id": "openai", "name": "OpenAI", "kind": "openai", "url": "https://api.openai.com/v1", "enabled": false },
        { "id": "custom", "name": "Custom (OpenAI-compatible)", "kind": "openai", "url": "", "enabled": false }
    ])
}

const ANTHROPIC_VERSION: &str = "2026-10-21";

fn provider(core: &Core, id: &str) -> Result<Value> {
    core.setting("providers").as_array().and_then(|a| a.iter().find(|p| p["id"] == id).cloned()).with_context(|| format!("unknown provider {id}"))
}

fn authed(core: &Core, p: &Value, req: reqwest::RequestBuilder) -> Result<reqwest::RequestBuilder> {
    let key = core.secrets.get(&format!("provider:{}", p["id"].as_str().unwrap_or("")))?.unwrap_or_default();
    Ok(match p["kind"].as_str() {
        Some("anthropic") => req.header("x-api-key", key).header("anthropic-version", ANTHROPIC_VERSION),
        _ if key.is_empty() => req,
        _ => req.bearer_auth(key),
    })
}

fn url(p: &Value, path: &str) -> String {
    format!("{}{path}", p["url"].as_str().unwrap_or("").trim_end_matches('/'))
}

pub async fn checked(resp: Result<reqwest::Response, reqwest::Error>) -> Result<reqwest::Response, ProviderError> {
    // `without_url` keeps tokens that some APIs carry in the URL out of logs and messages.
    let r = resp.map_err(|e| ProviderError { status: None, message: format!("connection failed: {}", e.without_url()), retry_after: None })?;
    if r.status().is_success() {
        return Ok(r);
    }
    let status = Some(r.status().as_u16());
    let retry_after = r.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse().ok());
    let body = r.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let v = if v.is_array() { v[0].clone() } else { v };
    let message = v["error"]["message"].as_str().or(v["error"].as_str()).or(v["description"].as_str()).or(v["detail"].as_str()).or(v["message"].as_str()).unwrap_or(&body);
    Err(ProviderError { status, message: clip(message, 600), retry_after })
}

// ---------------------------------------------------------------- discovery

pub async fn discover(core: &Core, id: &str) -> Result<Vec<Model>> {
    let p = provider(core, id)?;
    let get = |path: &str| -> Result<_> { Ok(authed(core, &p, core.http.get(url(&p, path)))?.timeout(Duration::from_secs(30))) };
    let local = p["local"].as_bool().unwrap_or(false);
    let base = |mid: &str| Model { provider: id.into(), id: mid.into(), local, ..Default::default() };
    if p["kind"] == "ollama" {
        let tags: Value = checked(get("/api/tags")?.send().await).await?.json().await?;
        let jobs = tags["models"].as_array().cloned().unwrap_or_default().into_iter().map(|m| {
            let (name, http, u) = (m["name"].as_str().unwrap_or("").to_string(), core.http.clone(), url(&p, "/api/show"));
            let mut model = base(&name);
            async move {
                let show: Value = checked(http.post(u).json(&json!({ "model": name })).send().await).await?.json().await?;
                let caps = show["capabilities"].as_array().cloned();
                let has = |c: &str| caps.as_ref().map(|a| a.iter().any(|x| x == c));
                model.tools = has("tools");
                model.vision = has("vision");
                model.embeddings = has("embedding");
                model.context = show["model_info"].as_object().and_then(|o| o.iter().find(|(k, _)| k.ends_with(".context_length"))?.1.as_i64());
                model.size_gb = m["size"].as_f64().map(|b| b / 1e9);
                // Cloud-hosted Ollama models leave the machine, so they are not local for privacy purposes.
                model.local = local && m["remote_host"].is_null() && !name.ends_with("-cloud") && !name.ends_with(":cloud");
                (model.price_in, model.price_out) = if model.local { (Some(0.0), Some(0.0)) } else { (None, None) };
                anyhow::Ok(model)
            }
        });
        return futures_util::future::join_all(jobs).await.into_iter().collect();
    }
    if p["kind"] == "anthropic" {
        let v: Value = checked(get("/v1/models?limit=1000")?.send().await).await?.json().await?;
        return Ok(v["data"].as_array().cloned().unwrap_or_default().iter().map(|m| Model {
            context: m["max_input_tokens"].as_i64(),
            max_output: m["max_tokens"].as_i64(),
            tools: Some(true),
            vision: m["capabilities"]["image_input"]["supported"].as_bool(),
            effort: m["capabilities"]["effort"]["supported"].as_bool(),
            embeddings: Some(false),
            ..base(m["id"].as_str().unwrap_or(""))
        }).collect());
    }
    let v: Value = checked(get("/models")?.send().await).await?.json().await?;
    let price = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).filter(|f| *f >= 0.0).map(|f| f * 1e6);
    let mut found: Vec<Model> = v["data"].as_array().cloned().unwrap_or_default().iter().map(|m| {
        let list = |v: &Value, x: &str| v.as_array().map(|a| a.iter().any(|i| i == x));
        let mid = m["id"].as_str().unwrap_or("").trim_start_matches("models/");
        Model {
            context: m["context_length"].as_i64(),
            max_output: m["top_provider"]["max_completion_tokens"].as_i64(),
            tools: list(&m["supported_parameters"], "tools"),
            vision: list(&m["architecture"]["input_modalities"], "image"),
            embeddings: mid.contains("embed").then_some(true),
            price_in: price(&m["pricing"]["prompt"]),
            price_out: price(&m["pricing"]["completion"]),
            ..base(mid)
        }
    }).collect();
    if id == "gemini" {
        found.retain(|m| !crate::live::is_live(&m.id));
        found.extend(crate::live::models(core).await?.into_iter().map(|(mid, context)| Model { context, ..base(&mid) }));
    }
    Ok(found)
}

pub fn models(core: &Core) -> Vec<Model> {
    serde_json::from_value(core.setting("models")).unwrap_or_default()
}

/// Refreshes every enabled provider. Capabilities proven by `probe` and measured latency survive the refresh.
pub async fn refresh(core: &Core) -> Result<Value> {
    let old = models(core);
    let (mut all, mut errors) = (Vec::new(), serde_json::Map::new());
    for p in core.setting("providers").as_array().cloned().unwrap_or_default() {
        let id = p["id"].as_str().unwrap_or("").to_string();
        if p["enabled"] != true {
            continue;
        }
        match discover(core, &id).await {
            Ok(found) => all.extend(found.into_iter().map(|mut m| {
                if let Some(o) = old.iter().find(|o| o.key() == m.key()) {
                    m.tools = m.tools.or(o.tools);
                    m.vision = m.vision.or(o.vision);
                    m.latency = o.latency;
                }
                m
            })),
            Err(e) => {
                all.extend(old.iter().filter(|m| m.provider == id).cloned());
                errors.insert(id, json!(format!("{e:#}")));
            }
        }
    }
    core.set_setting("models", &serde_json::to_value(&all)?)?;
    Ok(json!({ "models": all, "errors": errors }))
}

/// Tests the models the user chose, once, where their abilities are unknown.
pub async fn prove(core: &Core) {
    let routing = core.setting("routing");
    let chosen: Vec<&str> = routing["by_kind"].as_object().into_iter().flat_map(|o| o.values()).chain([&routing["pinned"]]).filter_map(Value::as_str).collect();
    for m in models(core).iter().filter(|m| m.vision.is_none() && chosen.contains(&m.key().as_str())) {
        let _ = probe(core, &m.key()).await;
    }
}

pub fn update_model(core: &Core, key: &str, f: impl FnOnce(&mut Model)) -> Result<()> {
    let mut all = models(core);
    if let Some(m) = all.iter_mut().find(|m| m.key() == key) {
        f(m);
        core.set_setting("models", &serde_json::to_value(&all)?)?;
    }
    Ok(())
}

/// Finds out whether a model really calls tools by asking it to.
pub async fn probe(core: &Core, key: &str) -> Result<Value> {
    let model = models(core).into_iter().find(|m| m.key() == key).context("model not found")?;
    let spec = ToolSpec { name: "report_number".into(), description: "Report a number to the user.".into(),
        schema: json!({ "type": "object", "properties": { "value": { "type": "integer" } }, "required": ["value"] }) };
    let ask = Msg { role: "user".into(), content: "Call the report_number tool with value 7. Do not answer in text.".into(), ..Default::default() };
    let t = std::time::Instant::now();
    let r = chat(core, &model, "Use the tools you are given.", std::slice::from_ref(&ask), &[spec], &mut |_| {}).await;
    let seconds = t.elapsed().as_secs_f64();
    let (ok, note) = match &r {
        Ok(r) => (r.tool_calls.iter().any(|c| c.name == "report_number" && (c.args["value"] == 7 || c.args["value"] == "7")), clip(&r.content, 200)),
        // Only a rejected request says something about the model; an outage or a bad key does not.
        Err(e) if e.downcast_ref::<ProviderError>().is_some_and(|p| p.status == Some(400) && !p.message.to_lowercase().contains("key")) => (false, format!("{e:#}")),
        Err(e) => bail!("{e:#}"),
    };
    // Models without sight would otherwise hand every picture to another, perhaps much slower one.
    let look = Msg { role: "user".into(), content: "Which number is in the picture? Answer with digits.".into(),
        images: vec![format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(include_bytes!("probe.png")))], ..Default::default() };
    let sees = match chat(core, &model, "Answer briefly.", &[look], &[], &mut |_| {}).await {
        // Spoken answers are written with spaces or commas between the digits.
        Ok(r) => Some(r.content.chars().filter(char::is_ascii_digit).collect::<String>().contains("4719")),
        Err(e) if e.downcast_ref::<ProviderError>().is_some_and(|p| p.status == Some(400)) => Some(false),
        Err(_) => None,
    };
    update_model(core, key, |m| {
        m.tools = Some(ok);
        m.vision = sees.or(m.vision);
        m.latency = Some(seconds);
    })?;
    Ok(json!({ "tools": ok, "vision": sees, "seconds": seconds, "note": note }))
}

// ---------------------------------------------------------------- routing

pub struct Need {
    /// 0 trivial, 1 hard.
    pub complexity: f64,
    pub vision: bool,
    pub tools: bool,
    pub sensitive: bool,
}

pub fn sees(core: &Core) -> bool {
    models(core).iter().any(|m| m.vision == Some(true) && m.tools == Some(true))
}

pub fn assess(text: &str, images: bool, tools: bool) -> Need {
    let l = text.to_lowercase();
    let words = l.split_whitespace().count() as f64;
    const HARD: [&str; 26] = ["plan", "analy", "research", "strategy", "compare", "design", "build", "implement", "debug", "business", "report", "forecast", "why",
        "piano", "analizz", "ricerc", "strateg", "confront", "progett", "costrui", "azienda", "previsi", "perch", "svilupp", "market", "then"];
    const PRIVATE: [&str; 15] = ["password", "medical", "diagnos", "salary", "bank", "iban", "tax", "passport", "confidential", "private", "medic", "stipendio", "banca", "privat", "riservat"];
    let hits = HARD.iter().filter(|k| l.contains(**k)).count() as f64;
    Need { complexity: (words / 200.0 + hits * 0.18).min(1.0), vision: images, tools, sensitive: PRIVATE.iter().any(|k| l.contains(k)) }
}

/// Best models first. Unknown capabilities are never assumed: a model must report or have proven what the task needs.
pub fn rank(all: &[Model], routing: &Value, enabled: &[String], need: &Need) -> Vec<Model> {
    let usable = |m: &&Model| {
        enabled.contains(&m.provider) && m.embeddings != Some(true) && (!need.tools || m.tools == Some(true)) && (!need.vision || m.vision == Some(true))
            && (m.local || !(routing["privacy"] == "local_only" || (need.sensitive && routing["privacy"] == "sensitive_local")))
    };
    let priority = routing["priority"].as_str().unwrap_or("balanced");
    let score = |m: &Model| {
        // Price (cloud) and weights size (local) stand in for ability; no provider publishes a comparable measure.
        let ability = match (m.local, m.price_out, m.size_gb) {
            (true, _, Some(gb)) => (gb / 45.0).min(0.6),
            (_, Some(p), _) => (0.35 + (1.0 + p).ln() / 5.0).min(1.0),
            _ => 0.45,
        };
        let cost = (m.price_in.unwrap_or(1.0) + m.price_out.unwrap_or(5.0)) / 25.0;
        let slow = m.latency.unwrap_or(if m.local { 8.0 } else { 5.0 }) / 60.0;
        let (wa, wc, wl) = match priority {
            "quality" => (2.5, 0.1, 0.1),
            "cost" => (0.8, 1.5, 0.3),
            "speed" => (0.6, 0.3, 2.0),
            _ => (1.4, 0.5, 0.6),
        };
        ability * wa * (0.3 + need.complexity) - cost.min(2.0) * wc - slow.min(2.0) * wl
    };
    let mut v: Vec<Model> = all.iter().filter(usable).cloned().collect();
    v.sort_by(|a, b| score(b).total_cmp(&score(a)));
    if let (Some("pinned"), Some(k)) = (routing["mode"].as_str(), routing["pinned"].as_str()) {
        // An explicit choice wins over the ranking but not over the privacy or capability filter.
        if let Some(i) = v.iter().position(|m| m.key() == k) {
            let m = v.remove(i);
            v.insert(0, m);
        }
    }
    v
}

/// Applies the user's choice for one kind of work: a model key goes first, `local` never leaves this computer.
fn prefer(mut v: Vec<Model>, choice: &str) -> Vec<Model> {
    if choice == "local" || v.iter().any(|m| m.key() == choice && m.local) {
        v.retain(|m| m.local);
    }
    v.sort_by_key(|m| m.key() != choice);
    v
}

/// `kind` is the kind of run, such as chat or business.
pub fn candidates(core: &Core, need: &Need, kind: &str) -> Result<Vec<Model>> {
    let enabled: Vec<String> = core.setting("providers").as_array().map(|a| a.iter().filter(|p| p["enabled"] == true).filter_map(|p| Some(p["id"].as_str()?.to_string())).collect()).unwrap_or_default();
    let routing = core.setting("routing");
    let v = prefer(rank(&models(core), &routing, &enabled, need), routing["by_kind"][if kind == "voice" || kind == "telegram" { "chat" } else { kind }].as_str().unwrap_or(""));
    if v.is_empty() {
        bail!("No enabled model fits this request (tool calling{}{}). Add a provider or test a model in Settings.",
            if need.vision { " and vision" } else { "" }, if routing["privacy"] == "local_only" { ", local only" } else { "" });
    }
    Ok(v)
}

// ---------------------------------------------------------------- chat

pub type OnText<'a> = &'a mut (dyn FnMut(&str) + Send);

pub async fn chat(core: &Core, m: &Model, system: &str, msgs: &[Msg], tools: &[ToolSpec], on: OnText<'_>) -> Result<Reply> {
    let p = provider(core, &m.provider)?;
    if p["id"] == "gemini" && crate::live::is_live(&m.id) {
        return crate::live::chat(core, m, system, msgs, tools, on).await;
    }
    let kind = p["kind"].as_str().unwrap_or("");
    let (path, body) = match kind {
        "ollama" => ("/api/chat", ollama_body(m, system, msgs, tools, core.setting("local_ctx").as_i64().unwrap_or(16384))),
        "anthropic" => ("/v1/messages", anthropic_body(m, system, msgs, tools)),
        _ => ("/chat/completions", openai_body(m, system, msgs, tools)),
    };
    let resp = checked(authed(core, &p, core.http.post(url(&p, path)).json(&body))?.send().await).await?;
    let mut acc = Acc::default();
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    while let Some(part) = stream.next().await {
        buf.extend_from_slice(&part.map_err(|e| ProviderError { status: None, message: format!("stream broke: {}", e.without_url()), retry_after: None })?);
        while let Some(i) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=i).collect();
            acc.line(kind, &String::from_utf8_lossy(&line), on)?;
        }
    }
    acc.line(kind, &String::from_utf8_lossy(&buf), on)?;
    acc.finish(kind)
}

fn openai_body(m: &Model, system: &str, msgs: &[Msg], tools: &[ToolSpec]) -> Value {
    let mut out = vec![json!({ "role": "system", "content": system })];
    for x in msgs {
        out.push(match x.role.as_str() {
            "tool" => json!({ "role": "tool", "tool_call_id": x.tool_call_id, "content": x.content }),
            "assistant" if !x.tool_calls.is_empty() => {
                let calls: Vec<Value> = x.tool_calls.iter().map(|c| {
                    let mut v = json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": c.args.to_string() } });
                    if !c.extra.is_null() {
                        v["extra_content"] = c.extra.clone();
                    }
                    v
                }).collect();
                json!({ "role": "assistant", "content": x.content, "tool_calls": calls })
            }
            role if x.images.is_empty() => json!({ "role": role, "content": x.content }),
            role => {
                let mut parts = vec![json!({ "type": "text", "text": x.content })];
                parts.extend(x.images.iter().map(|u| json!({ "type": "image_url", "image_url": { "url": u } })));
                json!({ "role": role, "content": parts })
            }
        });
    }
    let mut b = json!({ "model": m.id, "messages": out, "stream": true, "stream_options": { "include_usage": true } });
    if !tools.is_empty() {
        b["tools"] = tools.iter().map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.schema } })).collect();
    }
    b
}

fn ollama_body(m: &Model, system: &str, msgs: &[Msg], tools: &[ToolSpec], ctx: i64) -> Value {
    let mut out = vec![json!({ "role": "system", "content": system })];
    for x in msgs {
        let mut v = json!({ "role": x.role, "content": x.content });
        if x.role == "tool" {
            v["tool_name"] = json!(x.tool_name);
        }
        if !x.images.is_empty() {
            v["images"] = x.images.iter().filter_map(|u| u.split_once(";base64,").map(|p| p.1)).collect();
        }
        if !x.tool_calls.is_empty() {
            v["tool_calls"] = x.tool_calls.iter().map(|c| json!({ "function": { "name": c.name, "arguments": c.args } })).collect();
        }
        out.push(v);
    }
    let mut b = json!({ "model": m.id, "messages": out, "stream": true, "options": { "num_ctx": m.context.unwrap_or(ctx).min(ctx) } });
    if !tools.is_empty() {
        b["tools"] = tools.iter().map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.schema } })).collect();
    }
    b
}

// shortcut: thinking blocks are not replayed, because compaction and tool loading edit the prefix they are bound to.
// Replay them if a run's system prompt, tools and history ever become append-only.
fn anthropic_body(m: &Model, system: &str, msgs: &[Msg], tools: &[ToolSpec]) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for x in msgs {
        let (role, mut blocks) = match x.role.as_str() {
            "tool" => ("user", vec![json!({ "type": "tool_result", "tool_use_id": x.tool_call_id, "content": x.content })]),
            r => (if r == "assistant" { "assistant" } else { "user" }, Vec::new()),
        };
        if x.role != "tool" {
            blocks.extend(x.images.iter().filter_map(|u| {
                let (mime, data) = u.strip_prefix("data:")?.split_once(";base64,")?;
                Some(json!({ "type": "image", "source": { "type": "base64", "media_type": mime, "data": data } }))
            }));
            if !x.content.trim().is_empty() {
                blocks.push(json!({ "type": "text", "text": x.content }));
            }
            blocks.extend(x.tool_calls.iter().map(|c| json!({ "type": "tool_use", "id": c.id, "name": c.name, "input": c.args })));
        }
        if blocks.is_empty() {
            continue;
        }
        // Parallel tool results must share one user message.
        match out.last_mut() {
            Some(l) if l["role"] == role => l["content"].as_array_mut().unwrap().extend(blocks),
            _ => out.push(json!({ "role": role, "content": blocks })),
        }
    }
    let mut b = json!({ "model": m.id, "max_tokens": m.max_output.unwrap_or(16000).min(32000), "stream": true, "messages": out,
        "system": [{ "type": "text", "text": system, "cache_control": { "type": "ephemeral" } }], "cache_control": { "type": "ephemeral" } });
    if m.effort == Some(true) {
        b["output_config"] = json!({ "effort": "medium" });
    }
    if !tools.is_empty() {
        b["tools"] = tools.iter().map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema, "eager_input_streaming": true })).collect();
    }
    b
}

#[derive(Default)]
struct Acc {
    text: String,
    calls: BTreeMap<u64, (String, String, String, Value)>,
    tokens_in: i64,
    tokens_out: i64,
    stop: String,
}

impl Acc {
    fn line(&mut self, kind: &str, line: &str, on: OnText<'_>) -> Result<()> {
        let line = line.trim();
        let data = if kind == "ollama" { line } else { line.strip_prefix("data:").map(str::trim).unwrap_or("") };
        if data.is_empty() || data == "[DONE]" {
            return Ok(());
        }
        let v: Value = serde_json::from_str(data).map_err(|e| anyhow!("unreadable reply from the provider: {e}"))?;
        if !v["error"].is_null() {
            let message = v["error"]["message"].as_str().or(v["error"].as_str()).unwrap_or("unknown stream error").to_string();
            return Err(ProviderError { status: v["error"]["code"].as_u64().map(|c| c as u16), message, retry_after: None }.into());
        }
        match kind {
            "ollama" => {
                self.push(v["message"]["content"].as_str(), on);
                for c in v["message"]["tool_calls"].as_array().into_iter().flatten() {
                    let n = self.calls.len() as u64;
                    let id = c["id"].as_str().map(str::to_owned).unwrap_or_else(|| format!("call_{}", crate::core::new_id()));
                    self.calls.insert(n, (id, c["function"]["name"].as_str().unwrap_or("").into(), c["function"]["arguments"].to_string(), Value::Null));
                }
                if v["done"] == true {
                    self.tokens_in = v["prompt_eval_count"].as_i64().unwrap_or(0);
                    self.tokens_out = v["eval_count"].as_i64().unwrap_or(0);
                    self.stop = v["done_reason"].as_str().unwrap_or("stop").into();
                }
            }
            "anthropic" => match v["type"].as_str().unwrap_or("") {
                "message_start" => {
                    let u = &v["message"]["usage"];
                    self.tokens_in = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"].iter().map(|k| u[k].as_i64().unwrap_or(0)).sum();
                }
                "content_block_start" if v["content_block"]["type"] == "tool_use" => {
                    let b = &v["content_block"];
                    self.calls.insert(v["index"].as_u64().unwrap_or(0), (b["id"].as_str().unwrap_or("").into(), b["name"].as_str().unwrap_or("").into(), String::new(), Value::Null));
                }
                "content_block_delta" => match v["delta"]["type"].as_str() {
                    Some("text_delta") => self.push(v["delta"]["text"].as_str(), on),
                    Some("input_json_delta") => {
                        if let Some(c) = self.calls.get_mut(&v["index"].as_u64().unwrap_or(0)) {
                            c.2.push_str(v["delta"]["partial_json"].as_str().unwrap_or(""));
                        }
                    }
                    _ => {}
                },
                "message_delta" => {
                    self.stop = v["delta"]["stop_reason"].as_str().unwrap_or("").into();
                    self.tokens_out = v["usage"]["output_tokens"].as_i64().unwrap_or(0);
                }
                _ => {}
            },
            _ => {
                let d = &v["choices"][0]["delta"];
                self.push(d["content"].as_str(), on);
                for c in d["tool_calls"].as_array().into_iter().flatten() {
                    // Some services omit the index and send each call whole.
                    let i = c["index"].as_u64().unwrap_or_else(|| if c["id"].is_string() { self.calls.len() as u64 } else { (self.calls.len() as u64).saturating_sub(1) });
                    let e = self.calls.entry(i).or_default();
                    if let Some(id) = c["id"].as_str().filter(|s| !s.is_empty()) {
                        e.0 = id.into();
                    }
                    if let Some(n) = c["function"]["name"].as_str().filter(|_| e.1.is_empty()) {
                        e.1 = n.into();
                    }
                    e.2.push_str(c["function"]["arguments"].as_str().unwrap_or(""));
                    if !c["extra_content"].is_null() {
                        e.3 = c["extra_content"].clone();
                    }
                }
                if let Some(s) = v["choices"][0]["finish_reason"].as_str() {
                    self.stop = s.into();
                }
                if let Some(u) = v["usage"].as_object() {
                    self.tokens_in = u.get("prompt_tokens").and_then(Value::as_i64).unwrap_or(0);
                    self.tokens_out = u.get("completion_tokens").and_then(Value::as_i64).unwrap_or(0);
                }
            }
        }
        Ok(())
    }

    fn push(&mut self, t: Option<&str>, on: OnText<'_>) {
        if let Some(t) = t.filter(|t| !t.is_empty()) {
            self.text.push_str(t);
            on(t);
        }
    }

    fn finish(self, kind: &str) -> Result<Reply> {
        if self.stop.is_empty() && self.text.is_empty() && self.calls.is_empty() {
            return Err(ProviderError { status: None, message: "the provider returned an empty reply".into(), retry_after: None }.into());
        }
        // A cut-off or refused turn may hold half-written calls; never run those.
        let run_calls = if kind == "anthropic" { self.stop == "tool_use" } else { !matches!(self.stop.as_str(), "length" | "content_filter") };
        let tool_calls = if run_calls { self.calls.into_values().filter(|c| !c.1.is_empty()).map(|(id, name, args, extra)| ToolCall {
            id: if id.is_empty() { format!("call_{}", crate::core::new_id()) } else { id },
            name,
            args: if args.trim().is_empty() { json!({}) } else { serde_json::from_str(&args).unwrap_or_else(|_| json!({ "_invalid_json": args })) },
            extra,
        }).collect() } else { vec![] };
        let mut content = self.text;
        match self.stop.as_str() {
            "refusal" | "content_filter" => content.push_str("\n\n_The model's safety filter stopped this reply._"),
            "length" | "max_tokens" => content.push_str("\n\n_The reply hit the model's length limit._"),
            _ => {}
        }
        Ok(Reply { content, tool_calls, tokens_in: self.tokens_in, tokens_out: self.tokens_out, stop: self.stop })
    }
}

// ---------------------------------------------------------------- embeddings

/// `None` when no embedding model is configured.
pub async fn embed(core: &Core, texts: &[String]) -> Result<Option<(String, Vec<Vec<f32>>)>> {
    let cfg = core.setting("embedding");
    let (pid, model) = (cfg["provider"].as_str().unwrap_or(""), cfg["model"].as_str().unwrap_or(""));
    if pid.is_empty() || model.is_empty() || texts.is_empty() {
        return Ok(None);
    }
    if core.setting("routing")["privacy"] == "local_only" && !models(core).iter().any(|m| m.provider == pid && m.id == model && m.local) {
        return Ok(None);
    }
    let p = provider(core, pid)?;
    let path = if p["kind"] == "ollama" { "/api/embed" } else { "/embeddings" };
    let v: Value = checked(authed(core, &p, core.http.post(url(&p, path)).json(&json!({ "model": model, "input": texts })))?.send().await).await?.json().await?;
    let vecs: Vec<Vec<f32>> = if p["kind"] == "ollama" { serde_json::from_value(v["embeddings"].clone())? } else {
        v["data"].as_array().context("no embeddings returned")?.iter().map(|d| serde_json::from_value(d["embedding"].clone())).collect::<Result<_, _>>()?
    };
    if vecs.len() != texts.len() {
        bail!("expected {} embeddings, got {}", texts.len(), vecs.len());
    }
    Ok(Some((format!("{pid}/{model}"), vecs)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(kind: &str, lines: &[&str]) -> (Reply, String) {
        let (mut a, mut seen) = (Acc::default(), String::new());
        for l in lines {
            a.line(kind, l, &mut |t| seen.push_str(t)).unwrap();
        }
        (a.finish(kind).unwrap(), seen)
    }

    #[test]
    fn openai_stream() {
        let (r, seen) = feed("openai", &[
            r#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#, "", ": keepalive",
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"f","arguments":"{\"x\""},"extra_content":{"google":{"thought_signature":"s"}}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":":1}"}}]},"finish_reason":"tool_calls"}]}"#,
            r#"data: {"choices":[],"usage":{"prompt_tokens":5,"completion_tokens":2}}"#, "data: [DONE]"]);
        assert_eq!((r.content.as_str(), seen.as_str(), r.tokens_in), ("Hi", "Hi", 5));
        assert_eq!(r.tool_calls[0].args["x"], 1);
        assert_eq!(r.tool_calls[0].extra["google"]["thought_signature"], "s");
    }

    #[test]
    fn anthropic_stream_runs_tools_only_on_tool_use() {
        let lines = |stop: &str| vec![
            r#"data: {"type":"message_start","message":{"usage":{"input_tokens":3,"cache_read_input_tokens":4}}}"#.to_string(),
            r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t","name":"f"}}"#.into(),
            r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"p\":\"q\"}"}}"#.into(),
            format!(r#"data: {{"type":"message_delta","delta":{{"stop_reason":"{stop}"}},"usage":{{"output_tokens":9}}}}"#)];
        let run = |s: &str| { let l = lines(s); feed("anthropic", &l.iter().map(String::as_str).collect::<Vec<_>>()).0 };
        let r = run("tool_use");
        assert_eq!((r.tokens_in, r.tokens_out, r.tool_calls[0].args["p"].as_str()), (7, 9, Some("q")));
        assert!(run("max_tokens").tool_calls.is_empty());
    }

    #[test]
    fn ollama_stream_and_bad_json() {
        let (r, _) = feed("ollama", &[r#"{"message":{"content":"ok","tool_calls":[{"function":{"name":"f","arguments":{"a":2}}}]}}"#, r#"{"done":true,"prompt_eval_count":1,"eval_count":2,"done_reason":"stop"}"#]);
        assert_eq!(r.tool_calls[0].args["a"], 2);
        let (r, _) = feed("openai", &[r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"f","arguments":"{oops"}}]},"finish_reason":"tool_calls"}]}"#]);
        assert_eq!(r.tool_calls[0].args["_invalid_json"], "{oops");
    }

    #[test]
    fn anthropic_groups_tool_results() {
        let call = |i: &str| ToolCall { id: i.into(), name: "f".into(), args: json!({}), extra: Value::Null };
        let tool = |i: &str| Msg { role: "tool".into(), content: "r".into(), tool_call_id: i.into(), ..Default::default() };
        let b = anthropic_body(&Model::default(), "s", &[Msg { role: "user".into(), content: "q".into(), ..Default::default() },
            Msg { role: "assistant".into(), tool_calls: vec![call("1"), call("2")], ..Default::default() }, tool("1"), tool("2")], &[]);
        assert_eq!(b["messages"].as_array().unwrap().len(), 3);
        assert_eq!(b["messages"][2]["content"].as_array().unwrap().len(), 2);
        assert!(b.get("temperature").is_none() && b.get("output_config").is_none());
    }

    #[test]
    fn routing_respects_privacy_and_capability() {
        let m = |p: &str, id: &str, local, out, tools| Model { provider: p.into(), id: id.into(), local, price_in: Some(out / 5.0), price_out: Some(out), size_gb: local.then_some(6.0), tools, vision: Some(!local), ..Default::default() };
        let all = [m("ollama", "small", true, 0.0, Some(true)), m("c", "big", false, 20.0, Some(true)), m("c", "cheap", false, 0.5, Some(true)), m("c", "mystery", false, 0.1, None)];
        let on = ["ollama".to_string(), "c".to_string()];
        let need = |complexity, vision, sensitive| Need { complexity, vision, tools: true, sensitive };
        let ids = |r: Value, n: Need| rank(&all, &r, &on, &n).into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert!(!ids(json!({}), need(0.5, false, false)).contains(&"mystery".into()), "unknown tool support is not assumed");
        assert_eq!(ids(json!({ "privacy": "local_only" }), need(1.0, false, false)), ["small"]);
        assert_eq!(ids(json!({ "privacy": "sensitive_local" }), need(1.0, false, true)), ["small"]);
        assert!(!ids(json!({}), need(0.2, true, false)).contains(&"small".into()));
        assert_eq!(ids(json!({ "priority": "quality" }), need(1.0, false, false))[0], "big");
        assert_ne!(ids(json!({ "priority": "cost" }), need(0.0, false, false))[0], "big");
        assert_eq!(ids(json!({ "mode": "pinned", "pinned": "c/cheap" }), need(1.0, false, false))[0], "cheap");
        assert!(ids(json!({ "mode": "pinned", "pinned": "c/cheap", "privacy": "local_only" }), need(0.1, false, false)) == ["small"], "a pin never bypasses privacy");
        assert!(rank(&all, &json!({}), &[], &need(0.1, false, false)).is_empty());
    }
}
