CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS messages(
  id INTEGER PRIMARY KEY, conv TEXT NOT NULL, run_id TEXT, role TEXT NOT NULL, content TEXT NOT NULL,
  context TEXT NOT NULL DEFAULT '', images TEXT NOT NULL DEFAULT '[]', tool_calls TEXT NOT NULL DEFAULT '[]',
  tool_call_id TEXT, tool_name TEXT, compacted INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS messages_conv ON messages(conv, compacted, id);
CREATE TABLE IF NOT EXISTS runs(
  id TEXT PRIMARY KEY, conv TEXT NOT NULL, goal TEXT NOT NULL, kind TEXT NOT NULL, status TEXT NOT NULL,
  plan TEXT NOT NULL DEFAULT '[]', model TEXT, error TEXT, tainted INTEGER NOT NULL DEFAULT 0,
  tokens_in INTEGER NOT NULL DEFAULT 0, tokens_out INTEGER NOT NULL DEFAULT 0, cost REAL NOT NULL DEFAULT 0,
  started INTEGER NOT NULL, ended INTEGER);
CREATE TABLE IF NOT EXISTS steps(
  id INTEGER PRIMARY KEY, run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE, kind TEXT NOT NULL,
  name TEXT NOT NULL, input TEXT NOT NULL, output TEXT NOT NULL, status TEXT NOT NULL, ms INTEGER NOT NULL, ts INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS steps_run ON steps(run_id, id);
CREATE TABLE IF NOT EXISTS memories(
  id INTEGER PRIMARY KEY, kind TEXT NOT NULL, content TEXT NOT NULL, source TEXT NOT NULL DEFAULT '',
  importance INTEGER NOT NULL DEFAULT 3, created INTEGER NOT NULL, embedding BLOB, emb_model TEXT);
CREATE TABLE IF NOT EXISTS docs(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, mtime INTEGER NOT NULL, chunks INTEGER NOT NULL, indexed INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS chunks(id INTEGER PRIMARY KEY, doc_id INTEGER NOT NULL REFERENCES docs(id) ON DELETE CASCADE,
  n INTEGER NOT NULL, text TEXT NOT NULL, embedding BLOB, emb_model TEXT);
CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(text, content='chunks', content_rowid='id', tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER IF NOT EXISTS chunks_ai AFTER INSERT ON chunks BEGIN INSERT INTO chunks_fts(rowid,text) VALUES(new.id,new.text); END;
CREATE TRIGGER IF NOT EXISTS chunks_ad AFTER DELETE ON chunks BEGIN INSERT INTO chunks_fts(chunks_fts,rowid,text) VALUES('delete',old.id,old.text); END;
CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(content, content='memories', content_rowid='id', tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories BEGIN INSERT INTO memories_fts(rowid,content) VALUES(new.id,new.content); END;
CREATE TRIGGER IF NOT EXISTS memories_ad AFTER DELETE ON memories BEGIN INSERT INTO memories_fts(memories_fts,rowid,content) VALUES('delete',old.id,old.content); END;
CREATE TRIGGER IF NOT EXISTS memories_au AFTER UPDATE OF content ON memories BEGIN
  INSERT INTO memories_fts(memories_fts,rowid,content) VALUES('delete',old.id,old.content);
  INSERT INTO memories_fts(rowid,content) VALUES(new.id,new.content); END;
CREATE TABLE IF NOT EXISTS contacts(id INTEGER PRIMARY KEY, name TEXT NOT NULL, notes TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS contact_handles(channel TEXT NOT NULL, address TEXT NOT NULL, contact_id INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE, PRIMARY KEY(channel,address));
CREATE TABLE IF NOT EXISTS comms(
  id INTEGER PRIMARY KEY, channel TEXT NOT NULL, external_id TEXT NOT NULL, thread TEXT NOT NULL, sender TEXT NOT NULL,
  recipient TEXT NOT NULL, subject TEXT NOT NULL DEFAULT '', body TEXT NOT NULL, direction TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'received', unread INTEGER NOT NULL DEFAULT 1, attachments TEXT NOT NULL DEFAULT '[]',
  contact_id INTEGER REFERENCES contacts(id) ON DELETE SET NULL, ts INTEGER NOT NULL, UNIQUE(channel, external_id));
CREATE INDEX IF NOT EXISTS comms_ts ON comms(ts DESC);
CREATE TABLE IF NOT EXISTS businesses(
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, slug TEXT NOT NULL UNIQUE, tagline TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'idea', summary TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS facts(id INTEGER PRIMARY KEY, business_id INTEGER NOT NULL REFERENCES businesses(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, claim TEXT NOT NULL, status TEXT NOT NULL CHECK(status IN('verified','estimate')), source_url TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS milestones(id INTEGER PRIMARY KEY, business_id INTEGER NOT NULL REFERENCES businesses(id) ON DELETE CASCADE,
  title TEXT NOT NULL, due TEXT NOT NULL DEFAULT '', done INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS kpis(id INTEGER PRIMARY KEY, business_id INTEGER NOT NULL REFERENCES businesses(id) ON DELETE CASCADE,
  name TEXT NOT NULL, unit TEXT NOT NULL DEFAULT '', target REAL, UNIQUE(business_id,name));
CREATE TABLE IF NOT EXISTS kpi_points(id INTEGER PRIMARY KEY, kpi_id INTEGER NOT NULL REFERENCES kpis(id) ON DELETE CASCADE,
  day TEXT NOT NULL, value REAL NOT NULL, source TEXT NOT NULL CHECK(source IN('actual','estimate')), UNIQUE(kpi_id,day,source));
-- In cents. 'reported' income is not available until the user confirms it; 'reserved' is an expense that no payment has used yet.
CREATE TABLE IF NOT EXISTS money(id INTEGER PRIMARY KEY, business_id INTEGER NOT NULL REFERENCES businesses(id) ON DELETE CASCADE,
  ts INTEGER NOT NULL, cents INTEGER NOT NULL, what TEXT NOT NULL, status TEXT NOT NULL CHECK(status IN('reported','confirmed','reserved','spent')));
CREATE TABLE IF NOT EXISTS business_log(id INTEGER PRIMARY KEY, business_id INTEGER NOT NULL REFERENCES businesses(id) ON DELETE CASCADE, ts INTEGER NOT NULL, entry TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS tasks(
  id INTEGER PRIMARY KEY, title TEXT NOT NULL, notes TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT 'open' CHECK(status IN('open','doing','done')),
  priority INTEGER NOT NULL DEFAULT 2, due INTEGER, reminded INTEGER NOT NULL DEFAULT 0, source TEXT NOT NULL DEFAULT 'user',
  comm_id INTEGER REFERENCES comms(id) ON DELETE SET NULL, contact_id INTEGER REFERENCES contacts(id) ON DELETE SET NULL,
  business_id INTEGER REFERENCES businesses(id) ON DELETE CASCADE, created INTEGER NOT NULL, completed INTEGER);
CREATE TABLE IF NOT EXISTS events(
  id INTEGER PRIMARY KEY, title TEXT NOT NULL, starts INTEGER NOT NULL, ends INTEGER NOT NULL, location TEXT NOT NULL DEFAULT '',
  notes TEXT NOT NULL DEFAULT '', remind_min INTEGER NOT NULL DEFAULT 15, reminded INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS events_start ON events(starts);
CREATE TABLE IF NOT EXISTS dashboards(id INTEGER PRIMARY KEY, name TEXT NOT NULL, business_id INTEGER REFERENCES businesses(id) ON DELETE CASCADE,
  widgets TEXT NOT NULL, updated INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS automations(
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, trigger TEXT NOT NULL, prompt TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1,
  next_run INTEGER, last_run INTEGER, last_status TEXT, failures INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS clips(id INTEGER PRIMARY KEY, created INTEGER NOT NULL, seconds INTEGER NOT NULL, transcript TEXT NOT NULL, analysis TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS plugins(name TEXT PRIMARY KEY, hash TEXT NOT NULL, enabled INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS fetched(run_id TEXT NOT NULL, url TEXT NOT NULL, text TEXT NOT NULL, ts INTEGER NOT NULL, PRIMARY KEY(run_id,url));
CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, actor TEXT NOT NULL, action TEXT NOT NULL, risk TEXT NOT NULL, decision TEXT NOT NULL, detail TEXT NOT NULL);
