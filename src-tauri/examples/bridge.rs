//! Development only, never shipped: serves the interface's API on localhost so it can be tested in a normal browser.
//! Usage: cargo run --example bridge -- <profile folder>
use axum::{extract::State, http::{HeaderMap, StatusCode}, response::sse::{Event, Sse}, routing::{get, post}, Json, Router};
use lunaria_lib::{api, automations, background, core::{Core, Ctx}, plugins, secrets::Secrets};
use futures_util::StreamExt;
use serde_json::{json, Value};

async fn call(State(core): State<Ctx>, h: HeaderMap, Json(v): Json<Value>) -> (StatusCode, Json<Value>) {
    // Other websites open in the same browser must not reach this.
    if h.get("origin").and_then(|o| o.to_str().ok()).is_some_and(|o| o != "http://localhost:5173") {
        return (StatusCode::FORBIDDEN, Json(json!("wrong origin")));
    }
    match api::dispatch(&core, v["cmd"].as_str().unwrap_or(""), v["args"].clone()).await {
        Ok(v) => (StatusCode::OK, Json(v)),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!(format!("{e:#}")))),
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("give a profile folder"));
    // With LUNARIA_KEYRING the test profile uses the real credentials; storing one there changes them.
    let secrets = if std::env::var_os("LUNARIA_KEYRING").is_some() { Secrets::keyring() } else { Secrets::memory() };
    let core = Core::open(&dir.join("data"), &dir.join("workspace"), secrets)?;
    core.remote.assets(|p| std::fs::read(std::path::Path::new("../dist").join(p)).ok().map(|b| (b, if p.ends_with(".js") { "text/javascript" } else if p.ends_with(".css") { "text/css" } else if p.ends_with(".html") { "text/html" } else { "application/octet-stream" }.into())));
    automations::seed(&core)?;
    plugins::seed(&core)?;
    background(&core);
    let events = |State(core): State<Ctx>| async move {
        Sse::new(tokio_stream::wrappers::BroadcastStream::new(core.events.subscribe()).map(|e| Event::default().json_data(e.unwrap_or(json!({ "kind": "lagged" })))))
    };
    let app = Router::new().route("/api/call", post(call)).route("/api/events", get(events)).with_state(core);
    let at = format!("127.0.0.1:{}", std::env::var("PORT").unwrap_or("8799".into()));
    let l = tokio::net::TcpListener::bind(&at).await?;
    println!("bridge ready on http://{at}");
    Ok(axum::serve(l, app).await?)
}
