-- Keep the original status codes readable by existing clients.
ALTER TABLE messages ADD COLUMN failure_kind TEXT
    CHECK(failure_kind IN ('rejected','unknown','partial'));
UPDATE messages SET failure_kind='unknown' WHERE status='failed';
ALTER TABLE messages ADD COLUMN retry_guard TEXT;
ALTER TABLE messages ADD COLUMN retry_uuid TEXT;
ALTER TABLE channels ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;

-- Keep only counts when part of a batch is erased. Drop those too when
-- the last row goes away, including during automatic retention cleanup.
CREATE TABLE removed_results (
    batch TEXT NOT NULL,
    owner_id INTEGER NOT NULL,
    total INTEGER NOT NULL,
    failed INTEGER NOT NULL,
    PRIMARY KEY(batch,owner_id)
);
CREATE TRIGGER remember_removed_result AFTER DELETE ON messages
WHEN OLD.batch!=''
BEGIN
    INSERT INTO removed_results(batch,owner_id,total,failed)
        SELECT OLD.batch,coalesce(OLD.owner_id,0),1,OLD.status='failed'
        WHERE EXISTS(SELECT 1 FROM messages WHERE batch=OLD.batch)
        ON CONFLICT(batch,owner_id) DO UPDATE SET
            total=total+1,failed=failed+excluded.failed;
    DELETE FROM removed_results WHERE batch=OLD.batch
        AND NOT EXISTS(SELECT 1 FROM messages WHERE batch=OLD.batch);
END;
PRAGMA user_version=2;
