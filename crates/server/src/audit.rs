//! Append-only audit log for control actions.
//!
//! Rows are never changed. The only deletion is the retention prune, which
//! drops rows older than [`RETENTION_MS`]; migration 0007's triggers enforce
//! both in the database.
//!
//! Auditing fails open by decision: callers log a failed write and carry on,
//! so an unhealthy database (a full disk) does not take the controls away
//! from the owner who needs them to fix it.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sqlx::SqlitePool;
use thiserror::Error;
use utoipa::ToSchema;

/// Audit rows are kept for 365 days.
pub const RETENTION_MS: i64 = 365 * 24 * 60 * 60 * 1000;

/// One control action to record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditEntry<'a> {
    /// Who performed the action. Authentication replaces `anonymous` later.
    pub actor: &'a str,
    /// Stable action name, such as `process.kill`.
    pub action: &'a str,
    /// What the action was applied to.
    pub target: &'a str,
    /// Optional JSON detail.
    pub detail: Option<&'a str>,
}

/// One recorded action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct AuditRecord {
    /// Row id.
    pub id: i64,
    /// Unix epoch milliseconds.
    pub occurred_at_millis: i64,
    /// Who performed the action.
    pub actor: String,
    /// Stable action name.
    pub action: String,
    /// What the action was applied to.
    pub target: String,
    /// Optional JSON detail.
    pub detail: Option<String>,
}

/// Audit storage failures.
#[derive(Debug, Error)]
pub enum AuditError {
    /// The database rejected the write or read.
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

/// Append-only audit log.
#[derive(Debug, Clone)]
pub struct AuditLog {
    pool: SqlitePool,
}

impl AuditLog {
    /// Wraps an open database pool.
    #[must_use]
    pub const fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Opens an in-memory log with migrations applied; used by tests.
    pub async fn in_memory() -> Result<Self, crate::storage::StorageError> {
        Ok(Self::new(crate::storage::open_in_memory().await?))
    }

    /// Records one action and returns its row id.
    pub async fn record(&self, entry: AuditEntry<'_>) -> Result<i64, AuditError> {
        let result = sqlx::query(
            "INSERT INTO audit_log (occurred_at, actor, action, target, detail)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(now_millis())
        .bind(entry.actor)
        .bind(entry.action)
        .bind(entry.target)
        .bind(entry.detail)
        .execute(&self.pool)
        .await?;

        Ok(result.last_insert_rowid())
    }

    /// Returns the newest records first.
    pub async fn recent(&self, limit: u32) -> Result<Vec<AuditRecord>, AuditError> {
        let records = sqlx::query_as::<_, AuditRecord>(
            "SELECT id, occurred_at AS occurred_at_millis, actor, action, target, detail
             FROM audit_log ORDER BY id DESC LIMIT ?",
        )
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;

        Ok(records)
    }

    /// Deletes rows older than the retention window and returns how many.
    pub async fn prune(&self, now: i64) -> Result<u64, AuditError> {
        let result = sqlx::query("DELETE FROM audit_log WHERE occurred_at < ?")
            .bind(now.saturating_sub(RETENTION_MS))
            .execute(&self.pool)
            .await?;

        Ok(result.rows_affected())
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use sqlx::SqlitePool;

    use super::{AuditEntry, AuditLog, RETENTION_MS, now_millis};
    use crate::storage::open_in_memory;

    const MINUTE_MS: i64 = 60_000;

    /// A log whose rows were written at the given ages before now.
    async fn log_with_rows_aged(ages_ms: &[i64]) -> (AuditLog, SqlitePool) {
        let pool = open_in_memory().await.expect("in-memory database");
        let now = now_millis();
        for age in ages_ms {
            sqlx::query(
                "INSERT INTO audit_log (occurred_at, actor, action, target)
                 VALUES (?, 'test', 'test.mutate', 'thing')",
            )
            .bind(now - age)
            .execute(&pool)
            .await
            .expect("seed row");
        }
        (AuditLog::new(pool.clone()), pool)
    }

    #[tokio::test]
    async fn prune_drops_only_rows_past_a_year() {
        let (log, _) =
            log_with_rows_aged(&[RETENTION_MS + MINUTE_MS, RETENTION_MS - MINUTE_MS, 0]).await;

        assert_eq!(log.prune(now_millis()).await.expect("prune"), 1);
        assert_eq!(log.recent(10).await.expect("recent").len(), 2);
    }

    #[tokio::test]
    async fn a_row_is_never_changed() {
        let (_, pool) = log_with_rows_aged(&[0]).await;

        let result = sqlx::query("UPDATE audit_log SET actor = 'someone else'")
            .execute(&pool)
            .await;

        assert!(result.is_err(), "the update must be refused");
    }

    #[tokio::test]
    async fn a_row_inside_retention_cannot_be_deleted_even_by_a_forged_prune() {
        let (log, pool) = log_with_rows_aged(&[RETENTION_MS - MINUTE_MS]).await;

        assert!(
            sqlx::query("DELETE FROM audit_log")
                .execute(&pool)
                .await
                .is_err()
        );
        assert!(log.prune(now_millis() + 2 * RETENTION_MS).await.is_err());
        assert_eq!(log.recent(10).await.expect("recent").len(), 1);
    }

    #[tokio::test]
    async fn records_and_reads_one_row() {
        let log = AuditLog::in_memory().await.expect("in-memory audit log");

        let id = log
            .record(AuditEntry {
                actor: "test",
                action: "test.mutate",
                target: "thing",
                detail: Some(r#"{"reason":"test"}"#),
            })
            .await
            .expect("record");
        let records = log.recent(10).await.expect("recent");

        assert!(id > 0);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].actor, "test");
        assert_eq!(records[0].action, "test.mutate");
        assert_eq!(records[0].target, "thing");
        assert_eq!(records[0].detail.as_deref(), Some(r#"{"reason":"test"}"#));
        assert!(records[0].occurred_at_millis > 0);
    }

    #[tokio::test]
    async fn recent_returns_the_newest_first() {
        let log = AuditLog::in_memory().await.expect("in-memory audit log");
        for action in ["first", "second"] {
            log.record(AuditEntry {
                actor: "test",
                action,
                target: "thing",
                detail: None,
            })
            .await
            .expect("record");
        }

        let records = log.recent(10).await.expect("recent");

        assert_eq!(records.len(), 2);
        assert_eq!(records[0].action, "second");
        assert_eq!(records[1].action, "first");
    }
}
