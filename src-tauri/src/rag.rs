//! Search over memories and indexed files: full text always, embeddings when a model is configured.
use crate::{core::{now, Core}, providers};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

/// Turns free text into a safe FTS5 query.
fn fts_query(text: &str) -> String {
    let words: Vec<String> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2).take(24).map(|w| format!("\"{w}\"")).collect();
    words.join(" OR ")
}

pub fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}
fn cosine(a: &[f32], blob: &[u8]) -> f32 {
    if blob.len() != a.len() * 4 {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, b) in a.iter().zip(blob.chunks_exact(4)) {
        let y = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 { 0.0 } else { dot / (na * nb).sqrt() }
}

/// Reciprocal-rank fusion of full-text and vector hits.
// shortcut: scans every vector, fine to roughly 100k chunks; add a vector index beyond that.
async fn hybrid(core: &Core, table: &str, text_col: &str, query: &str, k: usize) -> Result<Vec<i64>> {
    let mut score: HashMap<i64, f64> = HashMap::new();
    let q = fts_query(query);
    if !q.is_empty() {
        let rows = core.q(&format!("SELECT rowid AS id FROM {table}_fts WHERE {table}_fts MATCH ? ORDER BY bm25({table}_fts) LIMIT 40"), &[&q])?;
        for (i, r) in rows.iter().enumerate() {
            *score.entry(r["id"].as_i64().unwrap_or(0)).or_default() += 1.0 / (60.0 + i as f64);
        }
    }
    // A failing embedding service must not break plain search.
    if let Ok(Some((model, v))) = providers::embed(core, &[query.to_string()]).await {
        let db = core.db.lock().unwrap();
        let mut st = db.prepare_cached(&format!("SELECT id, embedding FROM {table} WHERE emb_model=? AND {text_col} != ''"))?;
        let mut hits: Vec<(i64, f32)> = st.query_map([&model], |r| Ok((r.get::<_, i64>(0)?, cosine(&v[0], r.get_ref(1)?.as_blob().unwrap_or(&[])))))?.collect::<rusqlite::Result<_>>()?;
        hits.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (i, (id, s)) in hits.iter().take(40).enumerate() {
            if *s > 0.3 {
                *score.entry(*id).or_default() += 1.0 / (60.0 + i as f64);
            }
        }
    }
    let mut v: Vec<(i64, f64)> = score.into_iter().collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(v.into_iter().take(k).map(|x| x.0).collect())
}

pub async fn search_memories(core: &Core, query: &str, k: usize) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for id in hybrid(core, "memories", "content", query, k).await? {
        out.extend(core.one("SELECT id,kind,content,source,importance,created FROM memories WHERE id=?", &[&id])?);
    }
    Ok(out)
}

pub async fn search_files(core: &Core, query: &str, k: usize) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for id in hybrid(core, "chunks", "text", query, k).await? {
        out.extend(core.one("SELECT d.path, c.n, c.text FROM chunks c JOIN docs d ON d.id=c.doc_id WHERE c.id=?", &[&id])?);
    }
    Ok(out)
}

pub async fn save_memory(core: &Core, kind: &str, content: &str, source: &str, importance: i64) -> Result<i64> {
    let content = content.trim();
    if content.is_empty() {
        bail!("nothing to remember");
    }
    if let Some(m) = core.one("SELECT id FROM memories WHERE content=? COLLATE NOCASE", &[&content])? {
        return Ok(m["id"].as_i64().unwrap_or(0));
    }
    let emb = providers::embed(core, &[content.to_string()]).await.ok().flatten();
    let (model, blob) = emb.map(|(m, v)| (Some(m), Some(to_blob(&v[0])))).unwrap_or_default();
    let id = core.one("INSERT INTO memories(kind,content,source,importance,created,embedding,emb_model) VALUES(?,?,?,?,?,?,?) RETURNING id",
        &[&kind, &content, &source, &importance.clamp(1, 5), &now(), &blob, &model])?.context("saving memory")?;
    core.changed("memories");
    Ok(id["id"].as_i64().unwrap_or(0))
}

fn chunk(text: &str) -> Vec<String> {
    let (mut out, mut cur) = (Vec::new(), String::new());
    for para in text.split_inclusive('\n') {
        // Very long lines (minified files, CSV) are cut so that no chunk outgrows an embedding model.
        for piece in para.chars().collect::<Vec<_>>().chunks(1500).map(|c| c.iter().collect::<String>()) {
            if !cur.is_empty() && cur.len() + piece.len() > 1800 {
                let tail: String = cur.chars().rev().take(200).collect::<Vec<_>>().into_iter().rev().collect();
                out.push(std::mem::replace(&mut cur, tail));
            }
            cur.push_str(&piece);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

pub fn read_document(path: &Path) -> Result<String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if ext == "pdf" {
        let o = std::process::Command::new("pdftotext").arg("-layout").arg(path).arg("-").output().context("reading PDFs needs pdftotext (package poppler-utils)")?;
        return Ok(String::from_utf8_lossy(&o.stdout).into_owned());
    }
    if std::fs::metadata(path)?.len() > 5_000_000 {
        bail!("file is larger than 5 MB");
    }
    let bytes = std::fs::read(path)?;
    if bytes.iter().take(4000).any(|b| *b == 0) {
        bail!("not a text file");
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(if matches!(ext.as_str(), "html" | "htm") { crate::web::html_text(&text).1 } else { text })
}

/// Indexes a file or folder. Unchanged files are skipped and deleted ones are dropped.
pub async fn index(core: &Core, root: &Path) -> Result<Value> {
    let (mut files, mut stack) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(p) = stack.pop() {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_symlink() || (p != root && (name.starts_with('.') || matches!(name, "node_modules" | "target" | "dist"))) {
            continue;
        }
        if p.is_dir() {
            stack.extend(std::fs::read_dir(&p)?.flatten().map(|e| e.path()));
        } else if files.len() < 5000 {
            files.push(p);
        }
    }
    let (mut done, mut same, mut skipped) = (0, 0, 0);
    let prefix = root.to_string_lossy().into_owned();
    for d in core.q("SELECT id,path FROM docs", &[])? {
        let p = d["path"].as_str().unwrap_or("");
        if Path::new(p).starts_with(&prefix) && !Path::new(p).exists() {
            core.exec("DELETE FROM chunks WHERE doc_id=?", &[&d["id"].as_i64()])?;
            core.exec("DELETE FROM docs WHERE id=?", &[&d["id"].as_i64()])?;
        }
    }
    for f in &files {
        let path = f.to_string_lossy().into_owned();
        let mtime = std::fs::metadata(f)?.modified()?.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        if core.one("SELECT id FROM docs WHERE path=? AND mtime=?", &[&path, &mtime])?.is_some() {
            same += 1;
            continue;
        }
        let Ok(text) = read_document(f) else {
            skipped += 1;
            continue;
        };
        let parts = chunk(&text);
        let mut vectors: Vec<Option<(String, Vec<u8>)>> = Vec::new();
        for batch in parts.chunks(32) {
            match providers::embed(core, batch).await.ok().flatten() {
                Some((m, v)) => vectors.extend(v.iter().map(|x| Some((m.clone(), to_blob(x))))),
                None => vectors.extend(batch.iter().map(|_| None)),
            }
        }
        let mut db = core.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM chunks WHERE doc_id IN (SELECT id FROM docs WHERE path=?)", [&path])?;
        tx.execute("DELETE FROM docs WHERE path=?", [&path])?;
        tx.execute("INSERT INTO docs(path,mtime,chunks,indexed) VALUES(?,?,?,?)", rusqlite::params![path, mtime, parts.len() as i64, now()])?;
        let doc = tx.last_insert_rowid();
        for (n, (t, v)) in parts.iter().zip(vectors).enumerate() {
            let (m, b) = v.unzip();
            tx.execute("INSERT INTO chunks(doc_id,n,text,embedding,emb_model) VALUES(?,?,?,?,?)", rusqlite::params![doc, n as i64, t, b, m])?;
        }
        tx.commit()?;
        done += 1;
    }
    core.changed("docs");
    Ok(json!({ "indexed": done, "unchanged": same, "skipped": skipped }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::Core, secrets::Secrets};

    #[tokio::test]
    async fn index_search_update_delete() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("data"), &d.path().join("ws"), Secrets::memory()).unwrap();
        let ws = core.workspace.clone();
        std::fs::write(ws.join("a.md"), "The warehouse in Bologna opens at nine.").unwrap();
        std::fs::write(ws.join("b.bin"), [0u8, 1, 2]).unwrap();
        assert_eq!(index(&core, &ws).await.unwrap(), json!({ "indexed": 1, "unchanged": 0, "skipped": 1 }));
        assert_eq!(search_files(&core, "when does the bologna \"warehouse\" open?", 5).await.unwrap().len(), 1);
        assert!(search_files(&core, "\" OR * NEAR(", 5).await.unwrap().is_empty(), "query syntax is neutralised");
        std::fs::remove_file(ws.join("a.md")).unwrap();
        index(&core, &ws).await.unwrap();
        assert!(search_files(&core, "bologna", 5).await.unwrap().is_empty());
        let id = save_memory(&core, "fact", "Prefers trains to planes", "", 9).await.unwrap();
        assert_eq!(save_memory(&core, "fact", "prefers trains to planes", "", 3).await.unwrap(), id, "no duplicates");
        assert_eq!(search_memories(&core, "book trains", 3).await.unwrap()[0]["importance"], 5);
    }

    #[test]
    fn chunks_are_bounded_and_cosine_is_safe() {
        assert!(chunk(&"y".repeat(20_000)).iter().all(|c| c.len() <= 3400));
        assert_eq!(chunk("short"), ["short"]);
        assert!((cosine(&[1.0, 0.0], &to_blob(&[2.0, 0.0])) - 1.0).abs() < 1e-6);
        assert_eq!(cosine(&[1.0], &[0, 0]), 0.0);
    }
}
