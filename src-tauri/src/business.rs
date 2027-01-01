//! The business laboratory: workspaces, evidence, KPIs and financial projections.
use crate::{agent, automations, core::{clip, now, Core, Ctx}, files, tools::untrusted, work};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub fn slugify(s: &str) -> String {
    let t: String = s.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let t = t.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if t.is_empty() { "business".into() } else { t.chars().take(40).collect() }
}

pub fn log(core: &Core, id: i64, entry: &str) -> Result<()> {
    core.exec("INSERT INTO business_log(business_id,ts,entry) VALUES(?,?,?)", &[&id, &now(), &clip(entry, 1000)])?;
    core.changed("businesses");
    Ok(())
}

pub fn detail(core: &Core, id: i64) -> Result<Value> {
    let mut b = core.one("SELECT * FROM businesses WHERE id=?", &[&id])?.context("no such business")?;
    b["facts"] = json!(core.q("SELECT id,kind,claim,status,source_url FROM facts WHERE business_id=? ORDER BY status DESC, kind, id", &[&id])?);
    b["milestones"] = json!(core.q("SELECT id,title,due,done FROM milestones WHERE business_id=? ORDER BY due='', due, id", &[&id])?);
    b["kpis"] = json!(core.q("SELECT k.id,k.name,k.unit,k.target,(SELECT value FROM kpi_points p WHERE p.kpi_id=k.id AND source='actual' ORDER BY day DESC LIMIT 1) AS latest_actual,
        (SELECT day FROM kpi_points p WHERE p.kpi_id=k.id AND source='actual' ORDER BY day DESC LIMIT 1) AS latest_day FROM kpis k WHERE business_id=?", &[&id])?);
    b["tasks"] = json!(core.q("SELECT id,title,status,due,priority FROM tasks WHERE business_id=? ORDER BY status='done', due IS NULL, due", &[&id])?);
    b["log"] = json!(core.q("SELECT ts,entry FROM business_log WHERE business_id=? ORDER BY id DESC LIMIT 50", &[&id])?);
    let dir = core.workspace.join("businesses").join(b["slug"].as_str().unwrap_or(""));
    b["files"] = json!(files::list(&dir).unwrap_or_default());
    b["folder"] = json!(dir);
    Ok(b)
}

/// One month-by-month path. Revenue counts customers present at the start of each month plus new ones.
pub fn project(months: usize, start: f64, growth: f64, churn: f64, price: f64, unit: f64, fixed: f64, startup: f64) -> (Vec<[f64; 4]>, Option<usize>, f64) {
    let (mut customers, mut cash, mut low, mut rows, mut even) = (start, -startup, -startup, Vec::new(), None);
    for m in 1..=months {
        if m > 1 {
            customers = (customers * (1.0 + growth / 100.0 - churn / 100.0)).max(0.0);
        }
        let (rev, cost) = (customers * price, customers * unit + fixed);
        cash += rev - cost;
        low = low.min(cash);
        if even.is_none() && rev >= cost && rev > 0.0 {
            even = Some(m);
        }
        rows.push([customers, rev, cost, cash]);
    }
    (rows, even, (-low).max(0.0))
}

fn model(core: &Core, a: &Value, b: &Value) -> Result<String> {
    let n = |k: &str| a[k].as_f64().filter(|v| v.is_finite()).with_context(|| format!("{k} must be a number"));
    let months = a["months"].as_i64().unwrap_or(24).clamp(6, 60) as usize;
    let (start, growth, churn, price, unit, fixed, startup) = (n("start_customers")?, n("monthly_growth_pct")?, n("churn_pct")?, n("price")?, n("unit_cost")?, n("fixed_costs")?, n("startup_cost")?);
    for (k, v) in [("start_customers", start), ("churn_pct", churn), ("price", price), ("unit_cost", unit), ("fixed_costs", fixed), ("startup_cost", startup)] {
        if v < 0.0 {
            bail!("{k} cannot be negative");
        }
    }
    if churn > 100.0 || growth.abs() > 200.0 {
        bail!("churn must be at most 100% and growth within 200% a month");
    }
    let assumptions = a["assumptions"].as_str().unwrap_or("").trim();
    if assumptions.is_empty() {
        bail!("explain where the inputs come from in assumptions");
    }
    let cur = a["currency"].as_str().unwrap_or("EUR");
    let mut csv = String::from("scenario,month,customers,revenue,costs,cumulative_cash\n");
    let mut md = format!("# Financial projection: {}\n\n**Every figure here is an estimate calculated from assumptions, not a forecast of actual profit.**\n\nAssumptions: {assumptions}\n\nInputs: {start} customers at the start, {growth}% new customers and {churn}% lost per month, {price} {cur} revenue and {unit} {cur} cost per customer per month, {fixed} {cur} fixed costs per month, {startup} {cur} startup cost.\n\n| Scenario | First month that covers its costs | Startup cost recovered | Cash needed | Cash after {months} months |\n|---|---|---|---|---|\n", b["name"].as_str().unwrap_or(""));
    // Cautious halves growth and raises churn and costs; optimistic moves the same inputs the other way by less.
    for (name, g, c, f) in [("cautious", if growth > 0.0 { growth * 0.5 } else { growth * 1.5 }, (churn * 1.3).min(100.0), fixed * 1.15), ("base", growth, churn, fixed), ("optimistic", growth + growth.abs() * 0.25, churn * 0.85, fixed)] {
        let (rows, even, need) = project(months, start, g, c, price, unit, f, startup);
        for (i, r) in rows.iter().enumerate() {
            csv.push_str(&format!("{name},{},{:.1},{:.2},{:.2},{:.2}\n", i + 1, r[0], r[1], r[2], r[3]));
        }
        let back = rows.iter().rposition(|r| r[3] < 0.0).map_or(Some(1), |i| (i + 2 <= months).then_some(i + 2));
        let show = |m: Option<usize>| m.map(|m| format!("month {m}")).unwrap_or(format!("not within {months} months"));
        md.push_str(&format!("| {name} | {} | {} | {need:.0} {cur} | {:.0} {cur} |\n", show(even), show(back), rows.last().map_or(0.0, |r| r[3])));
    }
    let dir = core.workspace.join("businesses").join(b["slug"].as_str().unwrap_or(""));
    files::write(core, &dir.join("financial-model.csv"), &csv)?;
    files::write(core, &dir.join("financial-model.md"), &md)?;
    log(core, b["id"].as_i64().unwrap_or(0), "Financial projection calculated (estimates)")?;
    Ok(md)
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

pub fn tool(core: &Core, name: &str, a: &Value) -> Result<String> {
    let s = |k: &str| a[k].as_str();
    let business = || -> Result<Value> { core.one("SELECT * FROM businesses WHERE id=?", &[&a["business_id"].as_i64()])?.context("no such business") };
    match name {
        "business_save" => {
            if let Some(x) = s("status").filter(|x| !["idea", "validating", "building", "active", "paused", "closed"].contains(x)) {
                bail!("status '{x}' is not one of idea, validating, building, active, paused, closed");
            }
            let id = match a["id"].as_i64() {
                Some(id) => {
                    work::must_exist(core, "businesses", id)?;
                    core.exec("UPDATE businesses SET name=COALESCE(?2,name), tagline=COALESCE(?3,tagline), summary=COALESCE(?4,summary), status=COALESCE(?5,status) WHERE id=?1", &[&id, &s("name"), &s("tagline"), &s("summary"), &s("status")])?;
                    id
                }
                None => {
                    let n = s("name").filter(|n| !n.trim().is_empty()).context("a new business needs a name")?;
                    let (base, mut slug, mut i) = (slugify(n), slugify(n), 2);
                    while core.one("SELECT id FROM businesses WHERE slug=?", &[&slug])?.is_some() {
                        slug = format!("{base}-{i}");
                        i += 1;
                    }
                    std::fs::create_dir_all(core.workspace.join("businesses").join(&slug))?;
                    let id = core.one("INSERT INTO businesses(name,slug,tagline,summary,status,created) VALUES(?,?,?,?,?,?) RETURNING id",
                        &[&n, &slug, &s("tagline").unwrap_or(""), &s("summary").unwrap_or(""), &s("status").unwrap_or("idea"), &now()])?.context("saving the business")?["id"].as_i64().unwrap_or(0);
                    log(core, id, "Workspace created")?;
                    id
                }
            };
            if let Some(l) = s("log") {
                log(core, id, l)?;
            }
            core.changed("businesses");
            let b = core.one("SELECT slug FROM businesses WHERE id=?", &[&id])?.unwrap_or_default();
            Ok(format!("Business {id} saved. Its files go in businesses/{}/", b["slug"].as_str().unwrap_or("")))
        }
        "business_get" => Ok(match a["id"].as_i64() {
            Some(id) => serde_json::to_string_pretty(&detail(core, id)?)?,
            None => json!(core.q("SELECT id,name,tagline,status FROM businesses ORDER BY id DESC", &[])?).to_string(),
        }),
        "fact_add" => {
            let b = business()?;
            let (url, quote) = (s("source_url").unwrap_or(""), squash(s("quote").unwrap_or("")));
            // The page text kept by web_fetch decides, not the model's word.
            let page = core.one("SELECT text FROM fetched WHERE url=? ORDER BY ts DESC", &[&url])?;
            let verified = quote.chars().count() >= 12 && page.as_ref().is_some_and(|p| squash(p["text"].as_str().unwrap_or("")).contains(&quote));
            let status = if verified { "verified" } else { "estimate" };
            core.exec("INSERT INTO facts(business_id,kind,claim,status,source_url,created) VALUES(?,?,?,?,?,?)", &[&b["id"].as_i64(), &s("kind").unwrap_or("other"), &s("claim").unwrap_or(""), &status, &if page.is_some() { url } else { "" }, &now()])?;
            core.changed("businesses");
            Ok(if verified { "Recorded as verified: the quote is on the page.".into() } else if page.is_none() { "Recorded as an estimate: that page was not read with web_fetch.".into() } else { "Recorded as an estimate: the quote (12 characters or more) was not found on the page.".into() })
        }
        "milestone_save" => {
            let b = business()?;
            if let Some(d) = s("due").filter(|d| !d.is_empty()) {
                chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").context("due must be a date like 2026-03-01")?;
            }
            match a["id"].as_i64() {
                Some(id) => {
                    if core.exec("UPDATE milestones SET title=?, due=COALESCE(?,due), done=COALESCE(?,done) WHERE id=? AND business_id=?", &[&s("title"), &s("due"), &a["done"].as_bool(), &id, &b["id"].as_i64()])? == 0 {
                        bail!("no such milestone in this business");
                    }
                }
                None => {
                    core.exec("INSERT INTO milestones(business_id,title,due,done) VALUES(?,?,?,?)", &[&b["id"].as_i64(), &s("title"), &s("due").unwrap_or(""), &a["done"].as_bool().unwrap_or(false)])?;
                }
            }
            log(core, b["id"].as_i64().unwrap_or(0), &format!("Milestone: {}{}", s("title").unwrap_or(""), if a["done"] == true { " (done)" } else { "" }))?;
            Ok("Milestone saved.".into())
        }
        "kpi_record" => {
            let b = business()?;
            let day = s("day").map(str::to_owned).unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
            chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d").context("day must be a date like 2026-03-01")?;
            let source = s("source").unwrap_or("");
            if !["actual", "estimate"].contains(&source) {
                bail!("source must be actual or estimate");
            }
            let name = s("name").unwrap_or("").trim();
            core.exec("INSERT INTO kpis(business_id,name,unit,target) VALUES(?1,?2,COALESCE(?3,''),?4) ON CONFLICT(business_id,name) DO UPDATE SET unit=COALESCE(?3,unit), target=COALESCE(?4,target)", &[&b["id"].as_i64(), &name, &s("unit"), &a["target"].as_f64()])?;
            if a["value"].is_null() {
                if a["target"].is_null() {
                    bail!("give a value or a target");
                }
                core.changed("businesses");
                return Ok("Target saved. No figure was recorded.".into());
            }
            core.exec("INSERT INTO kpi_points(kpi_id,day,value,source) SELECT id,?1,?2,?3 FROM kpis WHERE business_id=?4 AND name=?5 ON CONFLICT(kpi_id,day,source) DO UPDATE SET value=?2", &[&day, &a["value"].as_f64(), &source, &b["id"].as_i64(), &name])?;
            if let Some(basis) = s("basis") {
                log(core, b["id"].as_i64().unwrap_or(0), &format!("{name} on {day}: {} ({source}). Basis: {basis}", a["value"]))?;
            }
            core.changed("businesses");
            automations::fire(core, "kpi.recorded", &format!("{} {} {} ({source})", b["name"].as_str().unwrap_or(""), name, a["value"]));
            Ok("Recorded.".into())
        }
        "financial_model" => model(core, a, &business()?),
        _ => bail!("unknown tool"),
    }
}

// ---------------------------------------------------------------- generating a business

/// One focused run. Small local models finish these, while the whole job in one conversation overwhelms them.
struct Stage {
    id: &'static str,
    title: &'static str,
    tools: &'static [&'static str],
    /// For the second try: searching again rarely helps, so it works with what is known.
    again: &'static [&'static str],
    steps: u64,
    ask: &'static str,
    /// What is still missing, or nothing when the stage is complete.
    missing: fn(&Core, i64, &Path) -> Option<String>,
}

fn count(core: &Core, table: &str, id: i64) -> i64 {
    core.one(&format!("SELECT COUNT(*) AS n FROM {table} WHERE business_id=?"), &[&id]).ok().flatten().and_then(|r| r["n"].as_i64()).unwrap_or(0)
}

fn lacks(dir: &Path, name: &str, chars: usize) -> Option<String> {
    let n = std::fs::read_to_string(dir.join(name)).map(|t| t.chars().count()).unwrap_or(0);
    (n < chars).then(|| format!("the file {name} ({})", if n == 0 { "it does not exist".into() } else { format!("only {n} characters so far") }))
}

const STAGES: [Stage; 7] = [
    Stage { id: "idea", title: "Opportunity", tools: &["web_search", "web_fetch", "fact_add", "business_save"], again: &["business_save"], steps: 16,
        ask: "Choose the business. Search for problems people already pay to solve, compare at least three candidates on demand, competition, startup cost and time to first sale, and pick one that a single person can start with little money. Then call business_save with id {id}, a name, a tagline and a summary of two or three sentences that says who pays for what and why you picked it.",
        missing: |c, id, _| c.one("SELECT name,summary FROM businesses WHERE id=?", &[&id]).ok().flatten().is_none_or(|b| b["name"] == UNNAMED || b["summary"] == "").then(|| "a name and summary saved with business_save".into()) },
    Stage { id: "evidence", title: "Evidence", tools: &["web_search", "web_fetch", "fact_add"], again: &["fact_add"], steps: 30,
        ask: "Collect the evidence. Search, open the best pages with web_fetch, and record each finding with fact_add: market, competitor, supplier, price, customer and risk. Put the page's exact words in quote; what you cannot quote is stored as an estimate. Look for evidence against the idea too. Record a finding as soon as you have it. Aim for eight, and stop there.",
        missing: |c, id, _| (count(c, "facts", id) < 5).then(|| "at least five findings recorded with fact_add".into()) },
    Stage { id: "plan", title: "Plan", tools: &["file_write"], again: &["file_write"], steps: 6,
        ask: "Write the file {dir}/plan.md: customer, problem, offer, price, channels, competitors, costs, risks, and what would prove the idea wrong. After a figure taken from a verified finding write [fact N] with its id. Write [estimate] after every other figure. About 700 words.",
        missing: |_, _, d| lacks(d, "plan.md", 1200) },
    Stage { id: "numbers", title: "Numbers", tools: &["financial_model"], again: &["financial_model"], steps: 6,
        ask: "Run financial_model once with cautious inputs that fit the plan, and explain in assumptions where each one comes from.",
        missing: |_, _, d| lacks(d, "financial-model.md", 200) },
    Stage { id: "brand", title: "Brand and website", tools: &["file_write"], again: &["file_write"], steps: 8,
        ask: "Write two files. First {dir}/brand.md: name, promise, tone, colours, and the note that name and domain still need a proper check. Then {dir}/site/index.html, a complete landing page:\n",
        missing: |_, _, d| lacks(d, "brand.md", 300).or_else(|| lacks(d, "site/index.html", 2000)) },
    Stage { id: "marketing", title: "Marketing", tools: &["file_write"], again: &["file_write"], steps: 6,
        ask: "Write the file {dir}/marketing.md: how to reach the first ten customers, channels, the first month of content, search terms, and a sales script.",
        missing: |_, _, d| lacks(d, "marketing.md", 900) },
    Stage { id: "roadmap", title: "Roadmap", tools: &["milestone_save", "task_save", "kpi_record"], again: &["milestone_save", "task_save", "kpi_record"], steps: 18,
        ask: "Set up the roadmap: four milestones with dates (milestone_save), five tasks for the first two weeks with due dates and business_id (task_save), and three KPIs with a unit and a target (kpi_record without a value, because nothing has been measured).",
        missing: |c, id, _| [("milestones", 3, "milestones"), ("tasks", 3, "tasks"), ("kpis", 2, "KPIs")].iter().filter(|(t, n, _)| count(c, t, id) < *n).map(|(t, n, w)| format!("{} more {w}", n - count(c, t, id))).reduce(|a, b| format!("{a}, {b}")) },
];

const UNNAMED: &str = "New idea";

fn folder(core: &Core, id: i64) -> Result<PathBuf> {
    let b = core.one("SELECT slug FROM businesses WHERE id=?", &[&id])?.context("the business was deleted")?;
    Ok(core.workspace.join("businesses").join(b["slug"].as_str().unwrap_or("")))
}

/// Everything known so far. Research came from outside, so the whole of it is marked.
fn known(core: &Core, id: i64) -> Result<String> {
    let b = core.one("SELECT name,tagline,summary FROM businesses WHERE id=?", &[&id])?.context("the business was deleted")?;
    let facts = core.q("SELECT id,kind,claim,status,source_url FROM facts WHERE business_id=? ORDER BY status DESC LIMIT 30", &[&id])?;
    let mut s = format!("Business: {b}\nFindings: {}\n", json!(facts));
    for (f, n) in [("plan.md", 6000), ("financial-model.md", 2500)] {
        if let Ok(t) = std::fs::read_to_string(folder(core, id)?.join(f)) {
            s.push_str(&format!("\n{f}:\n{}\n", clip(&t, n)));
        }
    }
    Ok(untrusted("business research", &s))
}

/// Models like to call a guess "sourced". Only a reference to a finding with a checked source survives, as a link to it.
fn honest(core: &Core, id: i64, text: &str) -> Result<String> {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((a, b)) = rest.find('[').and_then(|a| Some((a, a + rest[a..].find(']')?))) {
        let (mark, after) = (rest[a + 1..b].to_lowercase(), &rest[b + 1..]);
        out.push_str(&rest[..a]);
        let cited = mark.strip_prefix("fact ").and_then(|n| n.trim().parse::<i64>().ok());
        let claims = ["source", "verified", "fonte", "verificat", "fact "].iter().any(|w| mark.starts_with(w));
        if after.starts_with('(') || !claims {
            // An ordinary link or a check box. Only the bracket is passed over, since others may follow inside it.
            out.push('[');
            rest = &rest[a + 1..];
            continue;
        }
        let url = match cited {
            Some(n) => core.one("SELECT source_url FROM facts WHERE id=? AND business_id=? AND status='verified'", &[&n, &id])?.and_then(|f| f["source_url"].as_str().map(str::to_owned)),
            None => None,
        };
        match url {
            Some(u) => out.push_str(&format!("[fact {}]({u})", cited.unwrap_or(0))),
            None => out.push_str("[estimate]"),
        }
        rest = after;
    }
    Ok(out + rest)
}

/// Gives the folder the name of the chosen idea.
fn settle(core: &Core, id: i64) -> Result<()> {
    let b = core.one("SELECT name,slug FROM businesses WHERE id=?", &[&id])?.context("the business was deleted")?;
    let (name, old) = (b["name"].as_str().unwrap_or(""), b["slug"].as_str().unwrap_or(""));
    if name == UNNAMED || !old.starts_with("idea-") {
        return Ok(());
    }
    let mut slug = slugify(name);
    if core.one("SELECT id FROM businesses WHERE slug=?", &[&slug])?.is_some() {
        slug = format!("{slug}-{id}");
    }
    let dir = core.workspace.join("businesses");
    std::fs::rename(dir.join(old), dir.join(&slug))?;
    core.exec("UPDATE businesses SET slug=? WHERE id=?", &[&slug, &id])?;
    Ok(())
}

/// The dashboard has the same shape for every business, so no model is needed to design it.
fn dashboard(core: &Core, id: i64) -> Result<()> {
    if count(core, "dashboards", id) > 0 {
        return Ok(());
    }
    let name = core.one("SELECT name FROM businesses WHERE id=?", &[&id])?.unwrap_or_default();
    let kpis: Vec<Value> = core.q("SELECT name FROM kpis WHERE business_id=? LIMIT 4", &[&id])?.into_iter().map(|k| k["name"].clone()).collect();
    let mut w: Vec<Value> = kpis.iter().enumerate().map(|(i, k)| json!({ "type": "kpi", "title": k, "x": i * 3, "y": 0, "w": 3, "h": 4, "source": { "type": "kpi", "business_id": id, "names": [k] } })).collect();
    w.push(json!({ "type": "line", "title": "KPI", "x": 0, "y": 4, "w": 6, "h": 8, "source": { "type": "kpi", "business_id": id, "names": kpis } }));
    for (i, (ty, title, src)) in [("timeline", "Milestones", "milestones"), ("list", "Tasks", "tasks"), ("table", "Findings", "facts")].iter().enumerate() {
        w.push(json!({ "type": ty, "title": title, "x": if i % 2 == 0 { 6 } else { 0 }, "y": 4 + 8 * i.div_ceil(2), "w": 6, "h": 8, "source": { "type": src, "business_id": id } }));
    }
    crate::dashboards::save(core, &json!({ "name": name["name"], "business_id": id, "widgets": w })).map(|_| ())
}

async fn pipeline(core: &Ctx, id: i64) -> Result<String> {
    let wishes = core.one("SELECT entry FROM business_log WHERE business_id=? ORDER BY id LIMIT 1", &[&id])?.map(|r| r["entry"].as_str().unwrap_or("").to_string()).unwrap_or_default();
    let mut gaps = Vec::new();
    for s in &STAGES {
        for attempt in 0..2 {
            let dir = folder(core, id)?;
            let Some(gap) = (s.missing)(core, id, &dir) else { break };
            let mut text = format!("You are building business {id} for the user, one step at a time. This step: {}. Use business_id {id}.\n\n{}", s.title, s.ask.replace("{id}", &id.to_string()).replace("{dir}", &dir.to_string_lossy()));
            if s.id == "brand" {
                text.push_str(include_str!("../skills/website.md"));
            }
            text.push_str(&format!("\n\nDo only this step, without asking questions. Never invent sources, customers or results, and never call a projection a profit. Nothing is registered, bought, published or sent.\n\nStarting point and wishes: {wishes}"));
            if attempt == 1 {
                text.push_str(&format!("\n\nAn earlier try left this unfinished: {gap}. Complete exactly that now with what is already known; say what is an estimate."));
            }
            if s.id != "idea" {
                text.push_str(&format!("\n\n{}", known(core, id)?));
            }
            let conv = format!("run:business-{id}-{}{}", s.id, if attempt == 1 { "-2" } else { "" });
            let r = agent::run(core, agent::Request { conv, text, kind: "business".into(), tools: if attempt == 0 { s.tools } else { s.again }, steps: s.steps, ..Default::default() }).await;
            if let Err(e) = r {
                let t = format!("{e:#}");
                // The user's stop and a missing model end the whole job; a stage that ran out of steps does not.
                if t.contains("stopped by the user") || t.contains("No enabled model") || e.chain().any(|c| c.is::<crate::providers::ProviderError>()) {
                    return Err(e.context(format!("stopped at the step {}", s.title)));
                }
            }
            if s.id == "idea" {
                settle(core, id)?;
            }
            for f in ["plan.md", "marketing.md"] {
                let p = folder(core, id)?.join(f);
                if let Ok(t) = std::fs::read_to_string(&p) {
                    let h = honest(core, id, &t)?;
                    if h != t {
                        files::write(core, &p, &h)?;
                    }
                }
            }
        }
        match (s.missing)(core, id, &folder(core, id)?) {
            None => log(core, id, &format!("Step complete: {}", s.title))?,
            Some(_) if s.id == "idea" => bail!("no idea was settled; add a wish and try again"),
            Some(g) => {
                gaps.push(format!("{}: {g}", s.title));
                log(core, id, &format!("Step incomplete: {}", s.title))?;
            }
        }
    }
    if let Err(e) = dashboard(core, id) {
        gaps.push(format!("Dashboard: {e:#}"));
    }
    let text = format!("Write the closing report on this business for the user, in at most 250 words. Verdict first: pursue, test first, or drop. Then the strongest evidence for and against, the money needed, and the next step. Call estimates estimates.\n\n{}", known(core, id)?);
    let said = agent::run(core, agent::Request { conv: format!("run:business-{id}-report"), text, kind: "business".into(), tools: &["business_get"], steps: 3, ..Default::default() }).await?;
    let n = |st: &str| core.one("SELECT COUNT(*) AS n FROM facts WHERE business_id=? AND status=?", &[&id, &st]).ok().flatten().map_or(0, |r| r["n"].as_i64().unwrap_or(0));
    let mut out = format!("{said}\n\n---\n{} findings with a checked source, {} estimates.", n("verified"), n("estimate"));
    if !gaps.is_empty() {
        out.push_str(&format!("\n\nNot finished:\n{}", gaps.iter().map(|g| format!("- {g}")).collect::<Vec<_>>().join("\n")));
    }
    files::write(core, &folder(core, id)?.join("report.md"), &out)?;
    log(core, id, "Report ready")?;
    Ok(out)
}

/// Runs or continues the job in the background. Finished steps are skipped.
pub fn work_on(core: &Ctx, id: i64) {
    let core = core.clone();
    tokio::spawn(async move {
        let r = Box::pin(pipeline(&core, id)).await;
        let name = core.one("SELECT name FROM businesses WHERE id=?", &[&id]).ok().flatten().and_then(|b| b["name"].as_str().map(str::to_owned)).unwrap_or_default();
        agent::report(&core, &format!("run:business-{id}-report"), &name, r);
        core.changed("businesses");
    });
}

/// The business a run belongs to, from its conversation name.
pub fn of_run(conv: &str) -> Option<i64> {
    conv.strip_prefix("run:business-")?.split('-').next()?.parse().ok()
}

/// RANDOM GENERATE BUSINESS.
pub fn generate(core: &Ctx, hint: &str) -> Result<String> {
    let known: Vec<String> = core.q("SELECT name FROM businesses WHERE name!=?", &[&UNNAMED])?.iter().filter_map(|b| b["name"].as_str().map(str::to_owned)).collect();
    // A random starting point keeps repeated runs from converging on the same idea.
    const FIELDS: [&str; 16] = ["local services", "software for a narrow trade", "food and drink", "home and repair", "education", "health and fitness (non-medical)", "tourism", "pets", "sustainability and reuse", "events", "care for older people", "crafts and design", "business back office", "hobbies and collecting", "logistics", "digital content"];
    let pick = uuid::Uuid::new_v4().as_u128() as usize % FIELDS.len();
    // The workspace exists from the start, so findings cannot land on another business and partial work stays visible.
    let slug = format!("idea-{}", crate::core::new_id());
    std::fs::create_dir_all(core.workspace.join("businesses").join(&slug))?;
    let id = core.one("INSERT INTO businesses(name,slug,status,created) VALUES(?,?,'idea',?) RETURNING id", &[&UNNAMED, &slug, &now()])?.context("saving the business")?["id"].as_i64().unwrap_or(0);
    let mut start = if hint.trim().is_empty() { format!("Start looking in: {}. Leave that field if the evidence points elsewhere.", FIELDS[pick]) } else { clip(hint.trim(), 700) };
    if !known.is_empty() {
        start.push_str(&format!(" It must differ from: {}.", clip(&known.join(", "), 200)));
    }
    log(core, id, &start)?;
    work_on(core, id);
    Ok(format!("run:business-{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    #[test]
    fn projection_arithmetic() {
        let (r, even, need) = project(3, 10.0, 100.0, 0.0, 10.0, 2.0, 100.0, 50.0);
        assert_eq!(r[0], [10.0, 100.0, 120.0, -70.0]);
        assert_eq!(r[1], [20.0, 200.0, 140.0, -10.0]);
        assert_eq!((even, need), (Some(2), 70.0));
        assert_eq!(project(6, 0.0, 10.0, 0.0, 10.0, 2.0, 5.0, 0.0).1, None, "no customers never breaks even");
    }

    #[test]
    fn facts_need_real_evidence() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        tool(&core, "business_save", &json!({ "name": "Caffè & Co" })).unwrap();
        assert!(tool(&core, "business_save", &json!({ "name": "Caffè & Co" })).unwrap().contains("caff-co-2"));
        core.exec("INSERT INTO fetched VALUES('r','https://e.com','The market grew  by 12 percent\nin 2025.',1)", &[]).unwrap();
        let add = |url: &str, q: &str| tool(&core, "fact_add", &json!({ "business_id": 1, "kind": "market", "claim": "c", "source_url": url, "quote": q })).unwrap();
        assert!(add("https://e.com", "grew by 12 percent in 2025").contains("verified"));
        assert!(add("https://e.com", "grew by 90 percent in 2025").contains("estimate"));
        assert!(add("https://never-read.com", "grew by 12 percent in 2025").contains("estimate"));
        assert!(add("https://e.com", "").contains("estimate"));
        tool(&core, "kpi_record", &json!({ "business_id": 1, "name": "Revenue", "value": 5.0, "source": "estimate", "day": "2026-01-01" })).unwrap();
        assert!(detail(&core, 1).unwrap()["kpis"][0]["latest_actual"].is_null(), "estimates never show as actuals");
        assert!(tool(&core, "kpi_record", &json!({ "business_id": 1, "name": "x", "value": 1.0, "source": "guess" })).is_err());
        tool(&core, "kpi_record", &json!({ "business_id": 1, "name": "Customers", "target": 10.0, "source": "estimate" })).unwrap();
        assert!(core.q("SELECT * FROM kpi_points p JOIN kpis k ON k.id=p.kpi_id WHERE k.name='Customers'", &[]).unwrap().is_empty(), "a target is not a figure");
        let m = json!({ "business_id": 1, "start_customers": 5, "monthly_growth_pct": 20, "churn_pct": 5, "price": 30, "unit_cost": 5, "fixed_costs": 200, "startup_cost": 1000, "assumptions": "guesses" });
        assert!(tool(&core, "financial_model", &m).unwrap().contains("estimate"));
        assert!(core.workspace.join("businesses/caff-co/financial-model.csv").exists());
    }

    #[test]
    fn stages_know_what_is_missing() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        std::fs::create_dir_all(core.workspace.join("businesses/idea-x")).unwrap();
        core.exec("INSERT INTO businesses(name,slug,status,created) VALUES('New idea','idea-x','idea',0)", &[]).unwrap();
        let open = |core: &Core| STAGES.iter().filter(|s| (s.missing)(core, 1, &folder(core, 1).unwrap()).is_some()).map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(open(&core).len(), STAGES.len());
        tool(&core, "business_save", &json!({ "id": 1, "name": "Bici Viva", "summary": "s" })).unwrap();
        settle(&core, 1).unwrap();
        let dir = core.workspace.join("businesses/bici-viva");
        assert_eq!(folder(&core, 1).unwrap(), dir);
        std::fs::write(dir.join("plan.md"), "x".repeat(1300)).unwrap();
        for i in 0..3 {
            tool(&core, "milestone_save", &json!({ "business_id": 1, "title": format!("m{i}") })).unwrap();
            tool(&core, "kpi_record", &json!({ "business_id": 1, "name": format!("k{i}"), "target": 1.0, "source": "estimate" })).unwrap();
        }
        assert_eq!(open(&core), ["evidence", "numbers", "brand", "marketing", "roadmap"]);
        assert_eq!((STAGES[6].missing)(&core, 1, &dir).unwrap(), "3 more tasks");
        dashboard(&core, 1).unwrap();
        dashboard(&core, 1).unwrap();
        assert_eq!(count(&core, "dashboards", 1), 1);
        assert_eq!((of_run("run:business-12-idea-2"), of_run("run:ab")), (Some(12), None));
    }

    #[test]
    fn unsupported_source_marks_become_estimates() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), crate::secrets::Secrets::memory()).unwrap();
        core.exec("INSERT INTO businesses(id,name,slug,created) VALUES(1,'a','a',0)", &[]).unwrap();
        for (id, status) in [(1, "verified"), (2, "estimate")] {
            core.exec("INSERT INTO facts(id,business_id,kind,claim,status,source_url,created) VALUES(?,1,'market','c',?,'https://x.test/a',0)", &[&id, &status]).unwrap();
        }
        let t = "70% [sourced], 5 [fact 1], 6 [Fact 2], 7 [fact 9], [estimate], [x] done, [Verified](https://y.test) [";
        assert_eq!(honest(&core, 1, t).unwrap(), "70% [estimate], 5 [fact 1](https://x.test/a), 6 [estimate], 7 [estimate], [estimate], [x] done, [Verified](https://y.test) [");
        let once = honest(&core, 1, t).unwrap();
        assert_eq!(honest(&core, 1, &once).unwrap(), once, "running again changes nothing");
    }
}
