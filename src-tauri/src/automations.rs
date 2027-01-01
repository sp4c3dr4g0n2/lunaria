//! Scheduled, interval, one-time and event-driven automations, plus reminders.
use crate::{agent, core::{clip, now, Core, Ctx}, tools::untrusted, work};
use anyhow::{bail, Context, Result};
use chrono::{Local, TimeZone};
use serde_json::{json, Value};
use std::{str::FromStr, time::Duration};

pub const EVENTS: [&str; 5] = ["message.received", "task.done", "file.indexed", "kpi.recorded", "clip.created"];

/// Next time after `after`, or `None` for event triggers and one-time triggers that have passed.
pub fn next_run(trigger: &Value, after: i64) -> Result<Option<i64>> {
    match trigger["type"].as_str().unwrap_or("") {
        "cron" => {
            let expr = trigger["expr"].as_str().unwrap_or("").trim();
            let f: Vec<&str> = expr.split_whitespace().collect();
            if f.len() != 5 {
                bail!("cron needs five fields: minute hour day month weekday");
            }
            // The cron crate counts Sunday as 1; standard cron counts it as 0 or 7.
            let dow = f[4].split(',').map(|part| {
                let (range, step) = part.split_once('/').map(|(a, b)| (a, format!("/{b}"))).unwrap_or((part, String::new()));
                let names = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
                let one = |x: &str| x.parse::<usize>().ok().and_then(|n| names.get(n)).map(|s| s.to_string()).unwrap_or(x.to_string());
                match range.split_once('-') {
                    // A range that ends on Sunday wraps, so it is listed day by day.
                    Some((a, b)) if step.is_empty() && a.parse::<usize>().is_ok() && b.parse::<usize>().is_ok_and(|b| b <= 7) =>
                        (a.parse::<usize>().unwrap()..=b.parse::<usize>().unwrap()).map(|n| names[n].to_string()).collect::<Vec<_>>().join(","),
                    Some((a, b)) => format!("{}-{}{step}", one(a), one(b)),
                    None => format!("{}{step}", one(range)),
                }
            }).collect::<Vec<_>>().join(",");
            let s = cron::Schedule::from_str(&format!("0 {} {} {} {} {dow}", f[0], f[1], f[2], f[3])).map_err(|e| anyhow::anyhow!("invalid cron expression '{expr}': {e}"))?;
            let from = Local.timestamp_opt(after, 0).single().context("bad time")?;
            Ok(s.after(&from).next().map(|t| t.timestamp()))
        }
        "every" => {
            let m = trigger["minutes"].as_i64().filter(|m| *m >= 5).context("minutes must be 5 or more")?;
            Ok(Some(after + m * 60))
        }
        "random" => {
            let h = |k: &str| trigger[k].as_i64().filter(|h| (1..=24 * 60).contains(h)).with_context(|| format!("{k} must be between 1 and 1440"));
            let (a, b) = (h("min_hours")?, h("max_hours")?);
            if b <= a {
                bail!("max_hours must be more than min_hours");
            }
            Ok(Some(after + a * 3600 + (uuid::Uuid::new_v4().as_u128() % ((b - a) as u128 * 3600)) as i64))
        }
        "at" => {
            let t = work::parse_time(trigger["time"].as_str().unwrap_or(""))?;
            Ok((t > after).then_some(t))
        }
        "event" => {
            let e = trigger["event"].as_str().unwrap_or("");
            if !EVENTS.contains(&e) {
                bail!("event must be one of {}", EVENTS.join(", "));
            }
            Ok(None)
        }
        x => bail!("trigger type '{x}' must be cron, every, random, at or event"),
    }
}

pub fn save(core: &Core, a: &Value) -> Result<String> {
    let trigger = &a["trigger"];
    let next = next_run(trigger, now())?;
    if trigger["type"] == "at" && next.is_none() {
        bail!("that time has already passed");
    }
    let (name, prompt) = (a["name"].as_str().unwrap_or("").trim(), a["prompt"].as_str().unwrap_or("").trim());
    if name.is_empty() || prompt.is_empty() {
        bail!("an automation needs a name and a prompt");
    }
    let on = a["enabled"].as_bool().unwrap_or(true);
    match a["id"].as_i64() {
        Some(id) => {
            work::must_exist(core, "automations", id)?;
            core.exec("UPDATE automations SET name=?,trigger=?,prompt=?,enabled=?,next_run=?,failures=0 WHERE id=?", &[&name, &trigger.to_string(), &prompt, &on, &next, &id])?;
        }
        None => {
            core.exec("INSERT INTO automations(name,trigger,prompt,enabled,next_run) VALUES(?,?,?,?,?)", &[&name, &trigger.to_string(), &prompt, &on, &next])?;
        }
    }
    core.changed("automations");
    Ok(match next {
        Some(t) => format!("Saved. Next run: {}.", work::show_time(t)),
        None => "Saved. It runs when the event happens.".into(),
    })
}

/// Announces an event; matching automations start from the scheduler loop.
pub fn fire(core: &Core, event: &str, detail: &str) {
    core.emit("trigger", json!({ "event": event, "detail": detail }));
}

pub fn matches(trigger: &Value, event: &str, detail: &str) -> bool {
    trigger["type"] == "event" && trigger["event"] == event && trigger["contains"].as_str().is_none_or(|c| detail.to_lowercase().contains(&c.to_lowercase()))
}

pub fn start(core: &Ctx, a: &Value, detail: Option<(&str, &str)>) {
    let (id, name) = (a["id"].as_i64().unwrap_or(0), a["name"].as_str().unwrap_or("Automation").to_string());
    let mut text = format!("This is your scheduled automation \"{name}\". Do it now without asking questions. If there is nothing worth telling the user, reply with exactly: NOTHING\n\n{}", a["prompt"].as_str().unwrap_or(""));
    if let Some((event, d)) = detail {
        text.push_str(&format!("\n\nTriggered by {event}:\n{}", untrusted(event, &clip(d, 4000))));
    }
    let _ = core.exec("UPDATE automations SET last_run=?, last_status='running' WHERE id=?", &[&now(), &id]);
    core.changed("automations");
    let core = core.clone();
    tokio::spawn(async move {
        let conv = format!("run:{}", crate::core::new_id());
        let r = agent::run(&core, agent::Request { conv: conv.clone(), text, kind: "automation".into(), ..Default::default() }).await;
        let ok = r.is_ok();
        // Three failures in a row switch an automation off instead of failing forever.
        let _ = core.exec("UPDATE automations SET last_status=?1, failures=CASE WHEN ?1='ok' THEN 0 ELSE failures+1 END, enabled=CASE WHEN ?1!='ok' AND failures>=2 THEN 0 ELSE enabled END WHERE id=?2",
            &[&if ok { "ok" } else { "failed" }, &id]);
        core.changed("automations");
        if !matches!(&r, Ok(t) if t.trim().trim_matches('.') == "NOTHING") {
            agent::report(&core, &conv, &name, r);
        }
    });
}

/// Starts what is due. A computer that was asleep runs each missed automation once, not once per missed slot.
pub fn tick(core: &Ctx) -> Result<()> {
    let t = now();
    for a in core.q("SELECT * FROM automations WHERE enabled=1 AND next_run IS NOT NULL AND next_run<=?", &[&t])? {
        let trigger: Value = serde_json::from_str(a["trigger"].as_str().unwrap_or("{}"))?;
        let next = next_run(&trigger, t).ok().flatten();
        // Reserved before starting, so a slow or crashed run cannot start twice.
        core.exec("UPDATE automations SET next_run=?, enabled=? WHERE id=?", &[&next, &next.is_some(), &a["id"].as_i64()])?;
        if a["last_status"] != "running" || a["last_run"].as_i64().unwrap_or(0) < t - 6 * 3600 {
            start(core, &a, None);
        }
    }
    crate::business::tick(core)?;
    for e in core.q("SELECT id,title,starts,location FROM events WHERE reminded=0 AND starts-remind_min*60<=?1 AND ends>?1", &[&t])? {
        core.exec("UPDATE events SET reminded=1 WHERE id=?", &[&e["id"].as_i64()])?;
        core.notify(e["title"].as_str().unwrap_or("Event"), &format!("{} {}", work::show_time(e["starts"].as_i64().unwrap_or(0)), e["location"].as_str().unwrap_or("")));
    }
    for x in core.q("SELECT id,title,due FROM tasks WHERE reminded=0 AND status!='done' AND due IS NOT NULL AND due<=?", &[&t])? {
        core.exec("UPDATE tasks SET reminded=1 WHERE id=?", &[&x["id"].as_i64()])?;
        core.notify("Task due", x["title"].as_str().unwrap_or(""));
    }
    Ok(())
}

const SELF: &str = "Make one small, useful improvement to your own source code with self_dev. Use find_tools to load it. \
If a change is already in progress, finish or discard it. Otherwise start, read CLAUDE.md, and pick one thing that is clearly wrong or missing: an error the user would meet, a confusing text, a missing translation in src/t/it.ts, a small gap in a view, or a missing test. \
Keep it to a few dozen lines, never weaken a check or a test, never touch credentials, and do not repeat an earlier improvement (memory_search \"self-improvement\"). Then test, fix what fails, merge with a clear message, and install. \
If it does not pass after three tries, discard it. Save one memory that starts with \"self-improvement:\" and says what you changed or why you stopped. Tell the user in two sentences what is different.";

pub fn seed(core: &Core) -> Result<()> {
    if core.one("SELECT id FROM automations", &[])?.is_some() || core.setting("_seeded") == true {
        return Ok(());
    }
    for (name, expr, prompt) in [
        ("Daily briefing", "45 7 * * *", "Prepare my morning briefing: today's calendar, tasks that are due or overdue, unread messages that need me, and anything I promised someone. Use find_tools to load calendar and mail tools. Start with what matters most and suggest the first action. Keep it under 200 words."),
        ("Follow-ups", "30 16 * * 1-5", "Look through messages from the last three days. Find questions I have not answered and promises I made. Create a task for each new one with its message id, skipping any that already have a task, and draft replies where useful. Do not send anything. Tell me only what is new."),
        ("Business review", "0 9 * * 1", "For each active business, review KPIs, milestones and tasks. Point out what slipped, what the recorded actual numbers show, and the one next step with the most effect. If there is no active business, there is nothing to tell."),
    ] {
        save(core, &json!({ "name": name, "trigger": { "type": "cron", "expr": expr }, "prompt": prompt, "enabled": false }))?;
    }
    save(core, &json!({ "name": "Self-improvement", "trigger": { "type": "random", "min_hours": 20, "max_hours": 70 }, "prompt": SELF, "enabled": false }))?;
    core.set_setting("_seeded", &json!(true))
}

pub async fn scheduler(core: Ctx) {
    let mut events = core.events.subscribe();
    let mut every = tokio::time::interval(Duration::from_secs(20));
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = every.tick() => if let Err(e) = tick(&core) { eprintln!("scheduler: {e:#}"); },
            ev = events.recv() => if let Ok(ev) = ev {
                if ev["kind"] == "trigger" {
                    let (e, d) = (ev["data"]["event"].as_str().unwrap_or(""), ev["data"]["detail"].as_str().unwrap_or(""));
                    for a in core.q("SELECT * FROM automations WHERE enabled=1 AND trigger LIKE '%\"event\"%'", &[]).unwrap_or_default() {
                        let t: Value = serde_json::from_str(a["trigger"].as_str().unwrap_or("{}")).unwrap_or_default();
                        // One run at a time per automation: a burst of messages must not start a burst of runs.
                        if matches(&t, e, d) && a["last_status"] != "running" {
                            start(&core, &a, Some((e, d)));
                        }
                    }
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers() {
        let at = |s: &str| work::parse_time(s).unwrap();
        let cron = |e: &str, from: &str| next_run(&json!({ "type": "cron", "expr": e }), at(from)).unwrap().map(work::show_time).unwrap();
        // 2030-01-04 is a Friday.
        assert_eq!(cron("0 8 * * 1-5", "2030-01-04T09:00"), "Mon 2030-01-07 08:00");
        assert_eq!(cron("0 8 * * 0", "2030-01-04T09:00"), "Sun 2030-01-06 08:00");
        assert_eq!(cron("0 8 * * 6-7", "2030-01-05T09:00"), "Sun 2030-01-06 08:00");
        assert_eq!(cron("*/15 * * * *", "2030-01-04T09:01"), "Fri 2030-01-04 09:15");
        for bad in [json!({ "type": "cron", "expr": "* * *" }), json!({ "type": "cron", "expr": "99 * * * *" }), json!({ "type": "every", "minutes": 1 }), json!({ "type": "event", "event": "x" }), json!({})] {
            assert!(next_run(&bad, 0).is_err(), "{bad}");
        }
        for _ in 0..50 {
            let n = next_run(&json!({ "type": "random", "min_hours": 2, "max_hours": 3 }), 0).unwrap().unwrap();
            assert!((7200..10_800).contains(&n));
        }
        assert!(next_run(&json!({ "type": "random", "min_hours": 3, "max_hours": 3 }), 0).is_err());
        assert_eq!(next_run(&json!({ "type": "at", "time": "2020-01-01" }), now()).unwrap(), None);
        let t = json!({ "type": "event", "event": "message.received", "contains": "Invoice" });
        assert!(matches(&t, "message.received", "your invoice 12") && !matches(&t, "message.received", "hi") && !matches(&t, "task.done", "invoice"));
    }
}
