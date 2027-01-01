-- Version 1 upgrades the unversioned v0.1.0 database. Run in one transaction.
ALTER TABLE channels ADD COLUMN note TEXT NOT NULL DEFAULT '';
ALTER TABLE channels ADD COLUMN config TEXT NOT NULL DEFAULT '{}';
ALTER TABLE channels ADD COLUMN signing_key TEXT NOT NULL DEFAULT '';
ALTER TABLE channels ADD COLUMN token_hash TEXT;
ALTER TABLE channels ADD COLUMN created_at INTEGER;
CREATE UNIQUE INDEX channel_token ON channels(token_hash);

CREATE TABLE members (
    owner_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    member_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE RESTRICT,
    recipient TEXT NOT NULL,
    position INTEGER NOT NULL,
    PRIMARY KEY(owner_id, member_id),
    CHECK(owner_id != member_id)
);
CREATE INDEX member_of ON members(member_id);

ALTER TABLE messages ADD COLUMN description TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN render_mode TEXT NOT NULL DEFAULT 'raw';
ALTER TABLE messages ADD COLUMN url TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN recipient TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN batch TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN owner_id INTEGER;
ALTER TABLE messages ADD COLUMN link TEXT;
ALTER TABLE messages ADD COLUMN queued INTEGER NOT NULL DEFAULT 0;
CREATE INDEX batch_status ON messages(batch);
CREATE UNIQUE INDEX shared_link ON messages(link);
CREATE INDEX waiting ON messages(id) WHERE queued=1;

CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK(id=1),
    persist INTEGER NOT NULL DEFAULT 1,
    share INTEGER NOT NULL DEFAULT 0,
    base_url TEXT NOT NULL DEFAULT '',
    retention_days INTEGER NOT NULL DEFAULT 0,
    rpm INTEGER NOT NULL DEFAULT 120
);
INSERT INTO settings(id) VALUES(1);

CREATE TABLE hooks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT UNIQUE NOT NULL,
    enabled INTEGER NOT NULL,
    key_hash TEXT NOT NULL UNIQUE,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE RESTRICT,
    fields TEXT NOT NULL,
    template TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
PRAGMA user_version=1;
