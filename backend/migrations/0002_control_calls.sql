CREATE TABLE IF NOT EXISTS control_calls (
  id TEXT PRIMARY KEY,
  owner_kind TEXT NOT NULL CHECK(owner_kind IN ('run','session','evaluation')),
  owner_id TEXT NOT NULL,
  role TEXT NOT NULL,
  status TEXT NOT NULL,
  request_key TEXT NOT NULL,
  request_hash TEXT NOT NULL,
  body TEXT NOT NULL CHECK(json_valid(body)),
  created_at TEXT NOT NULL,
  UNIQUE(owner_kind,owner_id,role,request_key)
);
CREATE INDEX IF NOT EXISTS control_calls_owner ON control_calls(owner_kind,owner_id,status);
CREATE TABLE IF NOT EXISTS evaluation_keys (
  key TEXT PRIMARY KEY,
  request_hash TEXT NOT NULL,
  evaluation_id TEXT NOT NULL
);
