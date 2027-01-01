//! Tasks, calendar and contacts.
use crate::{automations, core::{now, Core}};
use anyhow::{bail, Context, Result};
use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{json, Value};

/// Accepts RFC 3339, local `YYYY-MM-DDTHH:MM[:SS]` and plain dates (start of day).
pub fn parse_time(s: &str) -> Result<i64> {
    let s = s.trim();
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Ok(t.timestamp());
    }
    let naive = ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"].iter().find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
        .or_else(|| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?.and_hms_opt(0, 0, 0))
        .with_context(|| format!("'{s}' is not a time like 2026-03-01T15:00"))?;
    // `latest` covers clock changes: repeated hours take the later one, skipped hours are refused.
    Local.from_local_datetime(&naive).latest().map(|t| t.timestamp()).context("that local time does not exist (clock change)")
}

pub fn show_time(ts: i64) -> String {
    Local.timestamp_opt(ts, 0).single().map(|t| t.format("%a %Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

pub fn delete(core: &Core, table: &str, id: i64) -> Result<String> {
    if !["memories", "tasks", "events", "automations", "dashboards", "contacts", "clips", "businesses", "milestones", "facts", "money"].contains(&table) {
        bail!("cannot delete from {table}");
    }
    if table == "businesses" && crate::business::busy(id) {
        bail!("work on this business is still running; stop it first");
    }
    if core.exec(&format!("DELETE FROM {table} WHERE id=?"), &[&id])? == 0 {
        bail!("nothing with id {id}");
    }
    if table == "businesses" {
        // SQLite gives the id to the next business, which must not inherit this conversation.
        core.exec("DELETE FROM messages WHERE conv='business-'||?1 OR conv LIKE 'run:business-'||?1||'-%'", &[&id])?;
    }
    core.changed(table);
    Ok("Deleted.".into())
}

/// Returns `id` when it names an existing row, or an error the model can act on.
pub fn must_exist(core: &Core, table: &str, id: i64) -> Result<i64> {
    core.one(&format!("SELECT id FROM {table} WHERE id=?"), &[&id])?.map(|_| id).with_context(|| format!("no entry {id} in {table}"))
}

pub fn tool(core: &Core, name: &str, a: &Value) -> Result<String> {
    let s = |k: &str| a[k].as_str();
    let time = |k: &str| s(k).filter(|x| !x.is_empty()).map(parse_time).transpose();
    match name {
        "task_save" => {
            if let Some(x) = s("status").filter(|x| !["open", "doing", "done"].contains(x)) {
                bail!("status '{x}' must be open, doing or done");
            }
            let due = time("due")?;
            let id = match a["id"].as_i64() {
                Some(id) => {
                    must_exist(core, "tasks", id)?;
                    core.exec("UPDATE tasks SET title=COALESCE(?2,title), notes=COALESCE(?3,notes), status=COALESCE(?4,status), priority=COALESCE(?5,priority),
                        due=CASE WHEN ?7 THEN ?6 ELSE due END, reminded=CASE WHEN ?7 THEN 0 ELSE reminded END,
                        completed=CASE WHEN ?4='done' THEN COALESCE(completed,?8) WHEN ?4 IS NOT NULL THEN NULL ELSE completed END WHERE id=?1",
                        &[&id, &s("title"), &s("notes"), &s("status"), &a["priority"].as_i64(), &due, &s("due").is_some(), &now()])?;
                    id
                }
                None => {
                    let title = s("title").filter(|t| !t.trim().is_empty()).context("a new task needs a title")?;
                    // Models often repeat a call; a second identical task helps nobody.
                    if let Some(t) = core.one("SELECT id FROM tasks WHERE title=? COLLATE NOCASE AND status!='done' AND business_id IS ?", &[&title, &a["business_id"].as_i64()])? {
                        bail!("task {} already has this title and is still open; pass its id to change it", t["id"]);
                    }
                    core.one("INSERT INTO tasks(title,notes,status,priority,due,source,comm_id,contact_id,business_id,created) VALUES(?,?,?,?,?,?,?,?,?,?) RETURNING id",
                        &[&title, &s("notes").unwrap_or(""), &s("status").unwrap_or("open"), &a["priority"].as_i64().unwrap_or(2), &due,
                          &if a["comm_id"].is_null() { "user" } else { "message" }, &a["comm_id"].as_i64(), &a["contact_id"].as_i64(), &a["business_id"].as_i64(), &now()])
                        .context("saving the task (do the linked ids exist?)")?.context("saving the task")?["id"].as_i64().unwrap_or(0)
                }
            };
            core.changed("tasks");
            if s("status") == Some("done") {
                let t = core.one("SELECT title FROM tasks WHERE id=?", &[&id])?.unwrap_or_default();
                automations::fire(core, "task.done", t["title"].as_str().unwrap_or(""));
            }
            Ok(format!("Task {id} saved."))
        }
        "task_list" => {
            let rows = core.q("SELECT t.id,t.title,t.notes,t.status,t.priority,t.due,t.business_id,c.name AS contact FROM tasks t LEFT JOIN contacts c ON c.id=t.contact_id
                WHERE (?1='all' OR (?1='done')=(t.status='done')) AND (?2 IS NULL OR t.business_id=?2) ORDER BY t.due IS NULL, t.due, t.priority LIMIT 100",
                &[&s("status").unwrap_or("open"), &a["business_id"].as_i64()])?;
            Ok(json!(with_times(rows, &["due"])).to_string())
        }
        "event_save" => {
            let (starts, ends) = (time("starts")?, time("ends")?);
            let id = match a["id"].as_i64() {
                Some(id) => {
                    let old = core.one("SELECT starts,ends FROM events WHERE id=?", &[&id])?.context("no such event")?;
                    let (os, oe) = (old["starts"].as_i64().unwrap_or(0), old["ends"].as_i64().unwrap_or(0));
                    let st = starts.unwrap_or(os);
                    // Moving an event keeps its length unless a new end is given.
                    let en = ends.unwrap_or(st + oe - os);
                    if en < st {
                        bail!("the event ends before it starts");
                    }
                    core.exec("UPDATE events SET title=COALESCE(?2,title), starts=?3, ends=?4, location=COALESCE(?5,location), notes=COALESCE(?6,notes), remind_min=COALESCE(?7,remind_min), reminded=CASE WHEN ?3!=starts THEN 0 ELSE reminded END WHERE id=?1",
                        &[&id, &s("title"), &st, &en, &s("location"), &s("notes"), &a["remind_min"].as_i64()])?;
                    id
                }
                None => {
                    let st = starts.context("a new event needs a start time")?;
                    if let Some(e) = core.one("SELECT id FROM events WHERE title=? COLLATE NOCASE AND starts=?", &[&s("title"), &st])? {
                        bail!("event {} already exists at that time; pass its id to change it", e["id"]);
                    }
                    let en = ends.unwrap_or(st + 3600);
                    if en < st {
                        bail!("the event ends before it starts");
                    }
                    core.one("INSERT INTO events(title,starts,ends,location,notes,remind_min,created) VALUES(?,?,?,?,?,?,?) RETURNING id",
                        &[&s("title").context("a new event needs a title")?, &st, &en, &s("location").unwrap_or(""), &s("notes").unwrap_or(""), &a["remind_min"].as_i64().unwrap_or(15), &now()])?.context("saving the event")?["id"].as_i64().unwrap_or(0)
                }
            };
            core.changed("events");
            let e = core.one("SELECT starts,ends FROM events WHERE id=?", &[&id])?.unwrap_or_default();
            let clash = core.q("SELECT title FROM events WHERE id!=? AND starts<? AND ends>?", &[&id, &e["ends"].as_i64(), &e["starts"].as_i64()])?;
            let note = if clash.is_empty() { String::new() } else { format!(" It overlaps with: {}.", clash.iter().filter_map(|c| c["title"].as_str()).collect::<Vec<_>>().join(", ")) };
            Ok(format!("Event {id} saved.{note}"))
        }
        "event_list" => {
            let from = time("from")?.unwrap_or(now() - 3600);
            let to = time("to")?.unwrap_or(from + 14 * 86400);
            Ok(json!(with_times(core.q("SELECT id,title,starts,ends,location,notes FROM events WHERE ends>=? AND starts<=? ORDER BY starts LIMIT 200", &[&from, &to])?, &["starts", "ends"])).to_string())
        }
        "contact_save" => {
            let name = s("name").unwrap_or("").trim();
            let id = match a["id"].as_i64() {
                Some(id) => {
                    must_exist(core, "contacts", id)?;
                    core.exec("UPDATE contacts SET name=?, notes=COALESCE(?,notes) WHERE id=?", &[&name, &s("notes"), &id])?;
                    id
                }
                None => core.one("INSERT INTO contacts(name,notes,created) VALUES(?,?,?) RETURNING id", &[&name, &s("notes").unwrap_or(""), &now()])?.context("saving the contact")?["id"].as_i64().unwrap_or(0),
            };
            for h in a["handles"].as_array().into_iter().flatten() {
                let (ch, ad) = (h["channel"].as_str().unwrap_or(""), h["address"].as_str().unwrap_or("").trim().to_lowercase());
                if ch.is_empty() || ad.is_empty() {
                    bail!("each handle needs channel and address");
                }
                core.exec("INSERT INTO contact_handles(channel,address,contact_id) VALUES(?1,?2,?3) ON CONFLICT(channel,address) DO UPDATE SET contact_id=?3", &[&ch, &ad, &id])?;
                core.exec("UPDATE comms SET contact_id=? WHERE channel=? AND (lower(sender)=? OR lower(recipient)=?)", &[&id, &ch, &ad, &ad])?;
            }
            core.changed("contacts");
            Ok(format!("Contact {id} saved."))
        }
        "contact_find" => {
            let q = format!("%{}%", s("query").unwrap_or(""));
            Ok(json!(core.q("SELECT c.id,c.name,c.notes,group_concat(h.channel||':'||h.address, ', ') AS handles FROM contacts c LEFT JOIN contact_handles h ON h.contact_id=c.id
                WHERE c.name LIKE ?1 OR EXISTS(SELECT 1 FROM contact_handles x WHERE x.contact_id=c.id AND x.address LIKE ?1) GROUP BY c.id LIMIT 20", &[&q])?).to_string())
        }
        _ => bail!("unknown tool"),
    }
}

fn with_times(mut rows: Vec<Value>, keys: &[&str]) -> Vec<Value> {
    for r in rows.iter_mut() {
        for k in keys {
            if let Some(t) = r[*k].as_i64() {
                r[*k] = json!(show_time(t));
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    #[test]
    fn tasks_and_events() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        tool(&core, "task_save", &json!({ "title": "Call Anna", "due": "2030-01-02T10:00" })).unwrap();
        tool(&core, "task_save", &json!({ "id": 1, "status": "done" })).unwrap();
        let t = core.one("SELECT * FROM tasks", &[]).unwrap().unwrap();
        assert!(t["due"].is_i64() && t["completed"].is_i64() && t["title"] == "Call Anna", "an update keeps other fields");
        assert_eq!(tool(&core, "task_list", &json!({})).unwrap(), "[]");
        assert!(tool(&core, "task_save", &json!({ "id": 9, "title": "x" })).is_err());
        assert!(tool(&core, "task_save", &json!({ "title": "x", "due": "tomorrow" })).is_err());
        tool(&core, "event_save", &json!({ "title": "A", "starts": "2030-01-02T10:00", "ends": "2030-01-02T12:00" })).unwrap();
        assert!(tool(&core, "event_save", &json!({ "title": "B", "starts": "2030-01-02T11:00" })).unwrap().contains("overlaps with: A"));
        let twice = json!({ "title": "Send the offer" });
        tool(&core, "task_save", &twice).unwrap();
        assert!(tool(&core, "task_save", &twice).is_err(), "an open task is not created twice");
        assert!(tool(&core, "event_save", &json!({ "title": "A", "starts": "2030-01-02T10:00" })).is_err(), "nor is an event");
        tool(&core, "event_save", &json!({ "id": 1, "starts": "2030-01-03T10:00" })).unwrap();
        let e = core.one("SELECT ends-starts AS len FROM events WHERE id=1", &[]).unwrap().unwrap();
        assert_eq!(e["len"], 7200);
        assert!(tool(&core, "event_save", &json!({ "title": "C", "starts": "2030-01-02T11:00", "ends": "2030-01-02T10:00" })).is_err());
        assert!(delete(&core, "settings", 1).is_err());
    }
}
