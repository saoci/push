-- A channel-bound credential must disappear with the channel, never become global.
CREATE TABLE named_tokens (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT UNIQUE NOT NULL COLLATE NOCASE,
    hash TEXT UNIQUE NOT NULL,
    channel_id INTEGER REFERENCES channels(id) ON DELETE CASCADE,
    can_send INTEGER NOT NULL,
    can_status INTEGER NOT NULL,
    can_retry INTEGER NOT NULL,
    enabled INTEGER NOT NULL,
    expires_at INTEGER,
    rpm INTEGER NOT NULL CHECK(rpm BETWEEN 1 AND 60000),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    rotated_at INTEGER,
    last_used_at INTEGER
);
CREATE INDEX named_token_channel ON named_tokens(channel_id);
-- Kept independent of named_tokens so that rotation does not transfer ownership.
ALTER TABLE messages ADD COLUMN issuer_hash TEXT;
PRAGMA user_version=4;
