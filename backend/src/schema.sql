PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;
PRAGMA busy_timeout = 5000;
PRAGMA temp_store = MEMORY;
PRAGMA secure_delete = ON;

CREATE TABLE IF NOT EXISTS channels (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT UNIQUE NOT NULL,
  kind TEXT NOT NULL,
  secret TEXT NOT NULL DEFAULT '',
  target TEXT NOT NULL DEFAULT '',
  enabled INTEGER NOT NULL DEFAULT 1,
  is_default INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX IF NOT EXISTS one_default ON channels(is_default) WHERE is_default=1;

INSERT INTO channels(id,name,kind,is_default)
  SELECT 1,'本地收件箱','inbox',1 WHERE NOT EXISTS(SELECT 1 FROM channels);

-- Retain the name and kind used at send time even after a channel is removed.
CREATE TABLE IF NOT EXISTS messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  channel_id INTEGER NOT NULL,
  channel TEXT NOT NULL,
  kind TEXT NOT NULL,
  title TEXT NOT NULL,
  content TEXT NOT NULL,
  created_at INTEGER NOT NULL DEFAULT (unixepoch()),
  status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','success','failed')),
  error TEXT
);
CREATE INDEX IF NOT EXISTS message_date ON messages(created_at);
CREATE INDEX IF NOT EXISTS message_status ON messages(status,id);

CREATE TABLE IF NOT EXISTS push_token (
  id INTEGER PRIMARY KEY CHECK(id=1),
  hash TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS site (
  id INTEGER PRIMARY KEY CHECK(id=1),
  name TEXT NOT NULL,
  logo TEXT NOT NULL
);
INSERT OR IGNORE INTO site(id,name,logo) VALUES(1,'Push','');

CREATE TABLE IF NOT EXISTS github_auth (
  id INTEGER PRIMARY KEY CHECK(id=1),
  origin TEXT NOT NULL,
  client_id TEXT NOT NULL,
  client_secret TEXT NOT NULL,
  user_id INTEGER NOT NULL CHECK(user_id>0),
  login TEXT NOT NULL,
  token_login INTEGER NOT NULL DEFAULT 1 CHECK(token_login IN (0,1))
);
