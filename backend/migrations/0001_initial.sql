CREATE TABLE IF NOT EXISTS entities (
  id TEXT NOT NULL,
  kind TEXT NOT NULL,
  body TEXT NOT NULL CHECK(json_valid(body)),
  created_at TEXT NOT NULL,
  PRIMARY KEY(kind,id)
);
CREATE INDEX IF NOT EXISTS entities_kind ON entities(kind, created_at DESC);
CREATE TABLE IF NOT EXISTS runs (
  id TEXT PRIMARY KEY,
  status TEXT NOT NULL,
  body TEXT NOT NULL CHECK(json_valid(body)),
  request_hash TEXT NOT NULL,
  idempotency_key TEXT UNIQUE,
  cancel_requested INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  run_id TEXT NOT NULL REFERENCES runs(id),
  type TEXT NOT NULL,
  payload TEXT NOT NULL CHECK(json_valid(payload)),
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS events_run_cursor ON events(run_id, id);
CREATE TABLE IF NOT EXISTS attempts (
  id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL REFERENCES runs(id),
  sample_id TEXT NOT NULL,
  node_id TEXT NOT NULL,
  attempt_no INTEGER NOT NULL,
  status TEXT NOT NULL,
  body TEXT NOT NULL CHECK(json_valid(body)),
  UNIQUE(run_id,sample_id,node_id,attempt_no)
);
CREATE TABLE IF NOT EXISTS activations (
  id TEXT PRIMARY KEY,
  prompt_id TEXT NOT NULL,
  body TEXT NOT NULL CHECK(json_valid(body)),
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS session_keys (
  key TEXT PRIMARY KEY,
  request_hash TEXT NOT NULL,
  session_id TEXT NOT NULL
);
