//! The Office: rooms of agents in a program of its own. Lunaria reaches it only through its command line, so either can change without the other.
use crate::{core::{clip, now, Core, Ctx}, phone, telegram};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::io::AsyncWriteExt;

/// What HR and the bosses reported, newest last.
const NEWS: &str = "_office_news";
/// The rooms in use, as `[number, name]`; Telegram's commands follow it.
pub const ROOMS: &str = "_office_rooms";

fn program() -> Option<PathBuf> {
    let d = dirs::data_dir()?;
    [d.join("the-office-app/current/office"), d.join("studio-agenti/stanza")].into_iter().find(|p| p.is_file())
}

async fn run(args: &[&str], input: &str, seconds: u64) -> Result<String> {
    let mut p = tokio::process::Command::new(program().context("The Office is not installed")?).args(args).env_remove("STANZA")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn()?;
    p.stdin.take().context("no input")?.write_all(input.as_bytes()).await?;
    let o = tokio::time::timeout(Duration::from_secs(seconds), p.wait_with_output()).await.context("The Office does not answer")??;
    if !o.status.success() {
        bail!("{}", clip(String::from_utf8_lossy(&o.stderr).lines().rev().find(|l| l.starts_with("Error")).unwrap_or("The Office could not do this").trim_start_matches("Error: "), 400));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn head(who: &str) -> Result<&str> {
    match who { "hr" | "boss" => Ok(who), _ => bail!("choose HR or the boss") }
}

pub async fn rooms() -> Result<Value> {
    Ok(serde_json::from_str::<Value>(&run(&["rooms", "--json"], "", 15).await?)?["rooms"].take())
}
pub async fn brief(room: u64, who: &str) -> Result<String> { run(&["brief", &room.to_string(), head(who)?], "", 100).await }
/// Only HR or the boss answers; the team stays as it is.
pub async fn ask(room: u64, who: &str, text: &str) -> Result<String> { run(&["ask", &room.to_string(), head(who)?], text, 310).await }
/// An order: HR and the boss decide together and change the team.
pub async fn order(room: u64, who: &str, text: &str) -> Result<String> { run(&["say", &room.to_string(), head(who)?], text, 30).await }
pub async fn key(room: u64, service: &str, value: &str) -> Result<()> { run(&["key", &room.to_string(), service], value, 20).await.map(|_| ()) }

/// Puts the user on the phone with a room's HR or boss, who starts with a briefing. What the user decides goes back to the room.
pub async fn call(core: &Ctx, room: u64, who: &str) -> Result<()> {
    let it = telegram::italian(core);
    let about = brief(room, who).await?;
    let name = format!("{} {} {room}", if who == "hr" { "HR" } else if it { "il Capo" } else { "the boss" }, if it { "della stanza" } else { "of room" });
    let heard = phone::call_owner(core, &name, &format!("The user asked to speak with you. Open with this briefing, in your own words, then ask how to go on: {about}")).await?;
    if heard.lines().any(|l| !l.starts_with("Lunaria:") && !l.trim().is_empty()) {
        let note = if it { "Questa e la trascrizione di una telefonata appena finita fra te e il direttore (chi non e Lunaria e il direttore). Esegui solo cio che ha deciso lui; se non ha deciso niente non cambiare niente:" } else { "Transcript of a call between you and the director. Do only what the director decided:" };
        order(room, who, &format!("{note}\n{}", clip(&heard, 5000))).await?;
    }
    Ok(())
}

/// Something HR or a boss wants the user to know. Comes from agents, so it is only ever shown, never obeyed.
pub fn report(core: &Core, room: &str, who: &str, kind: &str, text: &str) -> Result<()> {
    if !["hr", "capo"].contains(&who) { bail!("only HR and the boss may report") }
    if !["progress", "problem", "needed"].contains(&kind) { bail!("unknown kind") }
    let n = room.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<u64>().unwrap_or(0);
    let mut news = core.setting(NEWS).as_array().cloned().unwrap_or_default();
    // A room that repeats itself must not ring the phone every minute.
    let loud = !news.iter().any(|x| x["room"] == n && x["kind"] == kind && now() - x["ts"].as_i64().unwrap_or(0) < 10 * 60 * if now() > 100_000_000_000 { 1000 } else { 1 });
    news.push(json!({ "room": n, "who": if who == "hr" { "hr" } else { "boss" }, "kind": kind, "text": clip(text.trim(), 900), "ts": now() }));
    let cut = news.len().saturating_sub(60);
    core.set_setting(NEWS, &json!(news[cut..]))?;
    core.changed("office");
    if loud {
        let it = telegram::italian(core);
        let what = match (kind, it) { ("progress", true) => "progressi", ("progress", _) => "progress", ("problem", true) => "problema", ("problem", _) => "problem", (_, true) => "serve il tuo intervento", _ => "needs you" };
        core.notify(&format!("{} {n}: {what}", if it { "Stanza" } else { "Room" }), text);
    }
    Ok(())
}

pub async fn view(core: &Core) -> Result<Value> {
    Ok(json!({ "installed": program().is_some(), "rooms": if program().is_some() { rooms().await? } else { json!([]) }, "news": core.setting(NEWS).as_array().cloned().unwrap_or_default() }))
}

/// Keeps the list of rooms in use, so that a new room gets its own commands.
pub async fn watch(core: Ctx) {
    loop {
        if program().is_some() {
            if let Ok(r) = rooms().await {
                let used: Vec<Value> = r.as_array().into_iter().flatten().filter(|r| r["used"] == true).map(|r| json!([r["n"], clip(r["name"].as_str().unwrap_or(""), 60)])).collect();
                if core.setting(ROOMS) != json!(used) && core.set_setting(ROOMS, &json!(used)).is_ok() {
                    core.emit("office_rooms", Value::Null);
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

const LIGHTS: [(&str, &str, &str, &str); 8] = [("working", "🟢", "at work", "al lavoro"), ("slow", "🟡", "waiting", "in attesa"), ("note", "⚪", "unread note", "nota da leggere"), ("failing", "🔴", "tests failing", "prove fallite"), ("help", "🟠", "needs help", "serve aiuto"), ("paused", "🟣", "paused", "in pausa"), ("done", "🔵", "done", "finito"), ("stopped", "⚫", "stopped", "fermo")];

/// The camera of a room: its lights, as text.
pub fn camera(room: &Value, it: bool) -> String {
    let agents = room["agents"].as_array().cloned().unwrap_or_default();
    let has = |a: &Value, l: &str| a["lights"].as_array().is_some_and(|v| v.iter().any(|x| x == l));
    let mut t = format!("📷 {} {}  {}\n", if it { "Stanza" } else { "Room" }, room["n"], room["name"].as_str().unwrap_or(""));
    for (l, dot, en, ital) in LIGHTS {
        let n = agents.iter().filter(|a| has(a, l)).count();
        if n > 0 { t.push_str(&format!("{dot} {n} {}   ", if it { ital } else { en })); }
    }
    let live: Vec<String> = agents.iter().filter(|a| !has(a, "done") && !has(a, "stopped")).map(|a| format!("{} {}", LIGHTS.iter().filter(|l| has(a, l.0)).map(|l| l.1).collect::<String>(), a["id"].as_str().unwrap_or("").replace('_', " "))).collect();
    if agents.is_empty() { t.push_str(if it { "Vuota." } else { "Empty." }); }
    if !live.is_empty() { t.push_str(&format!("\n\n{}", live.iter().take(45).cloned().collect::<Vec<_>>().join("\n"))); }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    #[tokio::test]
    async fn reports_are_kept_and_do_not_nag() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        let mut rx = core.events.subscribe();
        assert!(report(&core, "stanza-03", "agente_1", "progress", "x").is_err() && report(&core, "stanza-03", "hr", "order", "x").is_err());
        for _ in 0..70 { report(&core, "stanza-03", "capo", "problem", "fermo").unwrap(); }
        report(&core, "principale", "hr", "progress", "fatto").unwrap();
        let news = core.setting(NEWS);
        assert_eq!((news.as_array().unwrap().len(), &news[0]["room"], &news[59]["room"]), (60, &json!(3), &json!(0)));
        let mut rung = 0;
        while let Ok(e) = rx.try_recv() { rung += (e["kind"] == "notify") as u8; }
        assert_eq!(rung, 2, "one notice per room and kind");
    }

    #[test]
    fn a_camera_shows_several_lights() {
        let t = camera(&json!({ "n": 1, "name": "sito", "agents": [{ "id": "uno_due", "lights": ["working", "failing"] }, { "id": "fine", "lights": ["done"] }] }), true);
        assert!(t.contains("🟢🔴 uno due") && t.contains("🔵 1 finito") && !t.contains("fine\n"), "{t}");
    }
}
