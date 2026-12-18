-- Records which factor failed, so password failures can be counted across
-- every source. Rows written before this migration carry 'unknown'.
ALTER TABLE login_failures ADD COLUMN factor TEXT NOT NULL DEFAULT 'unknown';
CREATE INDEX login_failures_factor_idx ON login_failures (factor, occurred_at);
