//! Dashboards made of validated widgets with live data sources.
use crate::core::{now, Core};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

pub const HELP: &str = r#"dashboard_save takes `widgets`, a list of objects. The grid has 12 columns; rows are about 40 px.

{ "type": "...", "title": "...", "x": 0, "y": 0, "w": 4, "h": 6, "source": {...}, "text": "..." }

Types: kpi (one big number, w 3 h 4), line, bar, area, pie (w 6 h 8), table, list, timeline (w 6 h 8), text (uses `text` in Markdown, no source).
Sources:
- { "type": "kpi", "business_id": 1, "names": ["Revenue", "Expenses"] }: values recorded with kpi_record. Estimates are labelled. Good for kpi, line, bar, area, table.
- { "type": "static", "rows": [{ "label": "Jan", "Sales": 10 }] }: fixed numbers the user gave you. `label` names each row; other keys are numeric series.
- { "type": "tasks", "business_id": 1 }, { "type": "milestones", "business_id": 1 }, { "type": "events" }, { "type": "messages" }: good for table, list, timeline.
- { "type": "facts", "business_id": 1 }: research findings with their status.
- { "type": "usage" }: tokens and cost per day of this assistant.
business_id is optional where the dashboard belongs to a business. The user can filter by period, drag and resize.
Editing: call dashboard_get, change the list, send the complete list back with the same id. Do not invent numbers; an empty chart that fills as data arrives is correct."#;

const TYPES: [&str; 9] = ["kpi", "line", "bar", "area", "pie", "table", "list", "timeline", "text"];
const SOURCES: [&str; 8] = ["kpi", "static", "tasks", "milestones", "events", "messages", "facts", "usage"];

pub fn validate(widgets: &Value) -> Result<Vec<Value>> {
    let list = widgets.as_array().context("widgets must be a list")?;
    if list.len() > 40 {
        bail!("at most 40 widgets");
    }
    let mut next_y = 0;
    list.iter().enumerate().map(|(i, w)| {
        let at = || format!("widget {}", i + 1);
        let ty = w["type"].as_str().filter(|t| TYPES.contains(t)).with_context(|| format!("{}: type must be one of {}", at(), TYPES.join(", ")))?;
        let src = &w["source"];
        if ty != "text" {
            let st = src["type"].as_str().filter(|t| SOURCES.contains(t)).with_context(|| format!("{}: source.type must be one of {}", at(), SOURCES.join(", ")))?;
            if st == "static" {
                let rows = src["rows"].as_array().with_context(|| format!("{}: a static source needs rows", at()))?;
                if rows.len() > 1000 || rows.iter().any(|r| !r.is_object()) {
                    bail!("{}: rows must be up to 1000 objects", at());
                }
                if ["line", "bar", "area", "pie", "kpi"].contains(&ty) && rows.iter().any(|r| r["label"].is_null() || r.as_object().is_some_and(|o| o.iter().any(|(k, v)| k != "label" && !v.is_number() && !v.is_null()))) {
                    bail!("{}: chart rows need a label, and every other value must be a number", at());
                }
            } else if ["line", "bar", "area", "pie", "kpi"].contains(&ty) && !["kpi", "usage"].contains(&st) {
                bail!("{}: {ty} needs a kpi, usage or static source", at());
            }
        }
        let n = |k: &str, d: i64, lo: i64, hi: i64| w[k].as_f64().map(|f| f.round() as i64).unwrap_or(d).clamp(lo, hi);
        let width = n("w", if ty == "kpi" { 3 } else { 6 }, 2, 12);
        let (h, y) = (n("h", if ty == "kpi" { 4 } else { 8 }, 2, 40), n("y", next_y, 0, 2000));
        next_y = next_y.max(y + h);
        Ok(json!({ "id": w["id"].as_str().map(str::to_owned).unwrap_or_else(crate::core::new_id), "type": ty, "title": w["title"].as_str().unwrap_or(""),
            "x": n("x", 0, 0, 12 - width), "y": y, "w": width, "h": h, "source": src, "text": w["text"].as_str().unwrap_or("") }))
    }).collect()
}

pub fn save(core: &Core, a: &Value) -> Result<String> {
    let widgets = json!(validate(&a["widgets"])?).to_string();
    let name = a["name"].as_str().unwrap_or("").trim();
    if name.is_empty() {
        bail!("a dashboard needs a name");
    }
    let id = match a["id"].as_i64() {
        Some(id) => {
            crate::work::must_exist(core, "dashboards", id)?;
            core.exec("UPDATE dashboards SET name=?, business_id=COALESCE(?,business_id), widgets=?, updated=? WHERE id=?", &[&name, &a["business_id"].as_i64(), &widgets, &now(), &id])?;
            id
        }
        None => core.one("INSERT INTO dashboards(name,business_id,widgets,updated) VALUES(?,?,?,?) RETURNING id", &[&name, &a["business_id"].as_i64(), &widgets, &now()]).context("saving the dashboard (does the business exist?)")?.context("saving the dashboard")?["id"].as_i64().unwrap_or(0),
    };
    core.changed("dashboards");
    Ok(format!("Dashboard {id} saved."))
}

pub fn get(core: &Core, id: Option<i64>) -> Result<String> {
    Ok(match id {
        None => json!(core.q("SELECT id,name,business_id FROM dashboards ORDER BY name", &[])?).to_string(),
        Some(id) => {
            let mut d = open(core, id)?;
            // Without this list a small model assumes a KPI is missing and records figures of its own.
            d["recorded_kpis"] = json!(core.q("SELECT k.name, count(p.day) AS points FROM kpis k LEFT JOIN kpi_points p ON p.kpi_id=k.id WHERE k.business_id=? GROUP BY k.id", &[&d["business_id"].as_i64()])?);
            serde_json::to_string_pretty(&d)?
        }
    })
}

pub fn open(core: &Core, id: i64) -> Result<Value> {
    let mut d = core.one("SELECT * FROM dashboards WHERE id=?", &[&id])?.context("no such dashboard")?;
    d["widgets"] = serde_json::from_str(d["widgets"].as_str().unwrap_or("[]"))?;
    Ok(d)
}

/// Rows for one widget. `days` limits the period; 0 means everything.
pub fn data(core: &Core, business: Option<i64>, source: &Value, days: i64) -> Result<Value> {
    let b = source["business_id"].as_i64().or(business);
    let since = if days > 0 { now() - days * 86400 } else { 0 };
    let day = if days > 0 { (chrono::Local::now() - chrono::Duration::days(days)).format("%Y-%m-%d").to_string() } else { String::new() };
    Ok(match source["type"].as_str().unwrap_or("") {
        "static" => json!({ "rows": source["rows"] }),
        "kpi" => {
            let names: Vec<String> = source["names"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_lowercase)).collect();
            let pts = core.q("SELECT k.name,k.unit,k.target,p.day,p.value,p.source FROM kpi_points p JOIN kpis k ON k.id=p.kpi_id WHERE (?1 IS NULL OR k.business_id=?1) AND p.day>=?2 ORDER BY p.day", &[&b, &day])?;
            let (mut rows, mut meta, mut estimated): (Vec<Value>, serde_json::Map<String, Value>, bool) = (Vec::new(), Default::default(), false);
            for p in pts {
                let base = p["name"].as_str().unwrap_or("").to_string();
                if !names.is_empty() && !names.contains(&base.to_lowercase()) {
                    continue;
                }
                let est = p["source"] == "estimate";
                estimated |= est;
                let key = if est { format!("{base} (estimate)") } else { base };
                if rows.last().is_none_or(|r| r["label"] != p["day"]) {
                    rows.push(json!({ "label": p["day"] }));
                }
                rows.last_mut().unwrap()[&key] = p["value"].clone();
                meta.insert(key, json!({ "unit": p["unit"], "target": p["target"] }));
            }
            json!({ "rows": rows, "meta": meta, "estimated": estimated })
        }
        "tasks" => json!({ "rows": core.q("SELECT title AS label,status,due AS time FROM tasks WHERE (?1 IS NULL OR business_id=?1) AND (?2=0 OR created>=?2 OR status!='done') ORDER BY status='done', due IS NULL, due LIMIT 200", &[&b, &since])? }),
        "milestones" => json!({ "rows": core.q("SELECT m.title AS label, CASE m.done WHEN 1 THEN 'done' ELSE 'open' END AS status, m.due AS date FROM milestones m WHERE (?1 IS NULL OR business_id=?1) ORDER BY m.due='', m.due", &[&b])? }),
        "events" => json!({ "rows": core.q("SELECT title AS label,starts AS time,location FROM events WHERE ends>=? ORDER BY starts LIMIT 100", &[&now()])? }),
        "messages" => json!({ "rows": core.q("SELECT CASE WHEN subject!='' THEN subject ELSE substr(body,1,80) END AS label,channel,sender,ts AS time FROM comms WHERE direction='in' AND ts>=? ORDER BY ts DESC LIMIT 100", &[&since])? }),
        "facts" => json!({ "rows": core.q("SELECT claim AS label,kind,status,source_url AS source FROM facts WHERE (?1 IS NULL OR business_id=?1) ORDER BY status DESC,kind", &[&b])? }),
        "usage" => json!({ "rows": core.q("SELECT date(started,'unixepoch','localtime') AS label, SUM(tokens_in) AS \"Input tokens\", SUM(tokens_out) AS \"Output tokens\", ROUND(SUM(cost),4) AS \"Cost (USD)\" FROM runs WHERE started>=? GROUP BY 1 ORDER BY 1", &[&since])? }),
        x => bail!("unknown source {x}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    #[test]
    fn validation() {
        let w = validate(&json!([{ "type": "line", "source": { "type": "kpi" }, "w": 99, "x": 9 }, { "type": "text", "text": "hi" }])).unwrap();
        assert_eq!((w[0]["w"].as_i64(), w[0]["x"].as_i64(), w[1]["y"].as_i64()), (Some(12), Some(0), Some(8)));
        for bad in [json!([{ "type": "gauge" }]), json!([{ "type": "line" }]), json!([{ "type": "pie", "source": { "type": "tasks" } }]), json!([{ "type": "bar", "source": { "type": "static", "rows": [{ "label": "a", "v": "x" }] } }]), json!({})] {
            assert!(validate(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn save_and_read_data() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        crate::business::tool(&core, "business_save", &json!({ "name": "B" })).unwrap();
        for (n, v, s) in [("Revenue", 10.0, "actual"), ("Expenses", 4.0, "actual"), ("Revenue", 12.0, "estimate")] {
            crate::business::tool(&core, "kpi_record", &json!({ "business_id": 1, "name": n, "value": v, "source": s, "day": "2026-01-01" })).unwrap();
        }
        save(&core, &json!({ "name": "Main", "business_id": 1, "widgets": [{ "type": "line", "source": { "type": "kpi", "names": ["revenue"] } }] })).unwrap();
        assert!(save(&core, &json!({ "id": 7, "name": "x", "widgets": [] })).is_err());
        let r = data(&core, Some(1), &json!({ "type": "kpi", "names": ["revenue"] }), 0).unwrap();
        assert_eq!(r["rows"], json!([{ "label": "2026-01-01", "Revenue": 10.0, "Revenue (estimate)": 12.0 }]));
        for s in SOURCES {
            data(&core, None, &json!({ "type": s }), 7).unwrap();
        }
    }
}
