//! Failed-login throttling.
//!
//! Two budgets apply. Every source gets five failures inside fifteen minutes,
//! then an exponential backoff capped at the window length; this gates both
//! factors. The passkey is the everyday login and the password is the
//! recovery path, so password failures also share one budget across every
//! source: three inside a day start a backoff from fifteen minutes, doubling
//! up to a day. Exhausting it blocks only the password; the passkey keeps
//! working. There is no permanent lockout; the rows age out.

use std::time::Duration;

use super::store::{AuthStore, StoreError};

const MINUTE_MS: i64 = 60 * 1000;
const DAY_MS: i64 = 24 * 60 * MINUTE_MS;

/// How one failure budget counts and delays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// Failures are counted over this window.
    pub window_ms: i64,
    /// The first failure count that triggers a delay.
    pub threshold: i64,
    /// The delay at the threshold; it doubles with every further failure.
    pub base_ms: i64,
    /// The delay cap.
    pub cap_ms: i64,
}

/// The per-source budget, shared by both factors.
pub const SOURCE_POLICY: Policy = Policy {
    window_ms: 15 * MINUTE_MS,
    threshold: 5,
    base_ms: MINUTE_MS,
    cap_ms: 15 * MINUTE_MS,
};

/// The password budget, shared by every source.
pub const PASSWORD_POLICY: Policy = Policy {
    window_ms: DAY_MS,
    threshold: 3,
    base_ms: 15 * MINUTE_MS,
    cap_ms: DAY_MS,
};

/// Failure rows older than this are deleted; it covers the longest window.
const RETENTION_MS: i64 = DAY_MS;

/// The login factor a failure belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Factor {
    /// The owner password, the recovery path.
    Password,
    /// A registered passkey, the everyday login.
    Passkey,
}

impl Factor {
    /// The stored and audited name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Passkey => "passkey",
        }
    }
}

/// Failure accounting per source and per factor.
#[derive(Debug, Clone)]
pub struct RateLimiter {
    store: AuthStore,
}

impl RateLimiter {
    /// Wraps the auth store.
    #[must_use]
    pub const fn new(store: AuthStore) -> Self {
        Self { store }
    }

    /// Records a failure and prunes old rows.
    pub async fn record_failure(
        &self,
        source: &str,
        factor: Factor,
        now: i64,
    ) -> Result<(), StoreError> {
        self.store
            .record_failure(source, factor.as_str(), now)
            .await?;
        self.store
            .delete_failures_before(now - RETENTION_MS)
            .await?;
        Ok(())
    }

    /// Returns how long the source must wait, if it is throttled.
    pub async fn retry_after(
        &self,
        source: &str,
        now: i64,
    ) -> Result<Option<Duration>, StoreError> {
        let policy = SOURCE_POLICY;
        let failures = self
            .store
            .failures_since(source, now - policy.window_ms)
            .await?;
        if backoff(policy, failures).is_none() {
            return Ok(None);
        }
        let last = self.store.last_failure(source).await?;
        Ok(remaining(policy, failures, last, now))
    }

    /// Returns how long every source must wait before the next password
    /// attempt, if the password budget is spent.
    pub async fn password_retry_after(&self, now: i64) -> Result<Option<Duration>, StoreError> {
        let policy = PASSWORD_POLICY;
        let factor = Factor::Password.as_str();
        let failures = self
            .store
            .factor_failures_since(factor, now - policy.window_ms)
            .await?;
        if backoff(policy, failures).is_none() {
            return Ok(None);
        }
        let last = self.store.last_factor_failure(factor).await?;
        Ok(remaining(policy, failures, last, now))
    }
}

fn remaining(policy: Policy, failures: i64, last: Option<i64>, now: i64) -> Option<Duration> {
    let delay = backoff(policy, failures)?;
    let waited = (now - last?).max(0);
    if waited >= delay {
        return None;
    }
    Some(Duration::from_millis(
        u64::try_from(delay - waited).unwrap_or_default(),
    ))
}

/// Exponential delay after a failure count; `None` below the threshold.
#[must_use]
pub fn backoff(policy: Policy, failures: i64) -> Option<i64> {
    if failures < policy.threshold {
        return None;
    }
    // A shift of 62 already saturates any positive base; capping the step
    // keeps `1 << 63` (a negative i64) out of the product.
    let step = u32::try_from((failures - policy.threshold).min(62)).unwrap_or_default();
    Some(
        policy
            .base_ms
            .saturating_mul(1_i64 << step)
            .min(policy.cap_ms),
    )
}

#[cfg(test)]
mod tests;
