-- Previous records cannot prove that their original targets are unchanged.
-- Keep their administrative retry guard NULL. Legacy credential guards still work.
ALTER TABLE messages ADD COLUMN route_guard TEXT;
ALTER TABLE messages ADD COLUMN retry_of TEXT;
ALTER TABLE messages ADD COLUMN completed_at INTEGER;
ALTER TABLE messages ADD COLUMN duration_ms INTEGER;
ALTER TABLE messages ADD COLUMN share_expires_at INTEGER;
ALTER TABLE settings ADD COLUMN share_hours INTEGER NOT NULL DEFAULT 0;

CREATE INDEX messages_by_channel ON messages(channel_id,created_at);
CREATE INDEX messages_by_owner ON messages(owner_id,created_at);
CREATE INDEX share_deadline ON messages(share_expires_at)
    WHERE link IS NOT NULL AND share_expires_at IS NOT NULL;
PRAGMA user_version=5;
