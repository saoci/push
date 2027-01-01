-- Preserve member order and hook secrets when upgrading a v2 database.
CREATE TABLE members_v3 (
    owner_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    member_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE RESTRICT,
    recipient TEXT NOT NULL,
    position INTEGER NOT NULL,
    PRIMARY KEY(owner_id, position),
    UNIQUE(owner_id, member_id, recipient),
    CHECK(owner_id != member_id)
);
INSERT INTO members_v3 SELECT owner_id,member_id,recipient,position FROM members;
DROP TABLE members;
ALTER TABLE members_v3 RENAME TO members;
CREATE INDEX member_of ON members(member_id);

CREATE TABLE hooks_v3 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT UNIQUE NOT NULL,
    enabled INTEGER NOT NULL,
    key_hash TEXT NOT NULL UNIQUE,
    channel_id INTEGER REFERENCES channels(id) ON DELETE RESTRICT,
    fields TEXT NOT NULL,
    template TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    revision INTEGER NOT NULL DEFAULT 0
);
INSERT INTO hooks_v3(id,name,enabled,key_hash,channel_id,fields,template,created_at)
    SELECT id,name,enabled,key_hash,channel_id,fields,template,created_at FROM hooks;
UPDATE sqlite_sequence SET seq=max(seq,coalesce((SELECT seq FROM sqlite_sequence WHERE name='hooks'),0))
    WHERE name='hooks_v3';
DROP TABLE hooks;
ALTER TABLE hooks_v3 RENAME TO hooks;

ALTER TABLE settings ADD COLUMN idempotency_hours INTEGER NOT NULL DEFAULT 24;
CREATE TABLE idempotency (
    key_hash TEXT PRIMARY KEY,
    fingerprint TEXT NOT NULL,
    batch TEXT NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX idempotency_deadline ON idempotency(expires_at);
PRAGMA user_version=3;
