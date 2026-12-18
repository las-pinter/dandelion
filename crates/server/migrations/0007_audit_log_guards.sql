-- The audit log is append-only. No row is ever changed, and a row may be
-- deleted only once it is past the 365-day retention (31 536 000 000 ms),
-- which is what the hourly retention prune removes.
CREATE TRIGGER audit_log_no_update
BEFORE UPDATE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log rows are never changed');
END;

CREATE TRIGGER audit_log_no_early_delete
BEFORE DELETE ON audit_log
WHEN OLD.occurred_at >= CAST(strftime('%s', 'now') AS INTEGER) * 1000 - 31536000000
BEGIN
    SELECT RAISE(ABORT, 'audit_log rows are kept for 365 days');
END;
