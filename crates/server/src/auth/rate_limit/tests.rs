use super::{Factor, PASSWORD_POLICY, RateLimiter, SOURCE_POLICY, backoff};
use crate::{auth::store::AuthStore, storage::open_in_memory};

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

async fn limiter() -> RateLimiter {
    RateLimiter::new(AuthStore::new(
        open_in_memory().await.expect("in-memory database"),
    ))
}

#[test]
fn source_backoff_starts_at_five_and_doubles() {
    assert_eq!(backoff(SOURCE_POLICY, 0), None);
    assert_eq!(backoff(SOURCE_POLICY, 4), None);
    assert_eq!(backoff(SOURCE_POLICY, 5), Some(MINUTE));
    assert_eq!(backoff(SOURCE_POLICY, 6), Some(2 * MINUTE));
    assert_eq!(backoff(SOURCE_POLICY, 7), Some(4 * MINUTE));
    assert_eq!(backoff(SOURCE_POLICY, 20), Some(15 * MINUTE));
}

#[test]
fn password_backoff_starts_at_three_and_caps_at_a_day() {
    assert_eq!(backoff(PASSWORD_POLICY, 2), None);
    assert_eq!(backoff(PASSWORD_POLICY, 3), Some(15 * MINUTE));
    assert_eq!(backoff(PASSWORD_POLICY, 4), Some(30 * MINUTE));
    assert_eq!(backoff(PASSWORD_POLICY, 10), Some(DAY));
}

#[test]
fn a_huge_failure_count_keeps_the_cap() {
    for failures in [SOURCE_POLICY.threshold + 63, 1_000, i64::MAX] {
        assert_eq!(backoff(SOURCE_POLICY, failures), Some(15 * MINUTE));
    }
}

#[tokio::test]
async fn five_failures_throttle_for_a_minute() {
    let limiter = limiter().await;
    let mut now = 1_000_000;

    for _ in 0..5 {
        limiter
            .record_failure("local", Factor::Passkey, now)
            .await
            .expect("record");
        now += 1;
    }

    let wait = limiter
        .retry_after("local", now)
        .await
        .expect("read")
        .expect("throttled");
    assert!(wait.as_millis() > 0);
    assert!(wait.as_millis() <= 60_000);
}

#[tokio::test]
async fn the_delay_expires_without_permanent_lockout() {
    let limiter = limiter().await;
    let mut now = 1_000_000;
    for _ in 0..5 {
        limiter
            .record_failure("local", Factor::Passkey, now)
            .await
            .expect("record");
        now += 1;
    }

    assert!(
        limiter
            .retry_after("local", now + MINUTE)
            .await
            .expect("read")
            .is_none()
    );
}

#[tokio::test]
async fn sources_are_isolated() {
    let limiter = limiter().await;
    for _ in 0..5 {
        limiter
            .record_failure("a", Factor::Passkey, 1_000)
            .await
            .expect("record");
    }

    assert!(
        limiter
            .retry_after("a", 1_000)
            .await
            .expect("read")
            .is_some()
    );
    assert!(
        limiter
            .retry_after("b", 1_000)
            .await
            .expect("read")
            .is_none()
    );
}

#[tokio::test]
async fn old_failures_fall_out_of_the_window() {
    let limiter = limiter().await;
    for _ in 0..5 {
        limiter
            .record_failure("a", Factor::Passkey, 1_000)
            .await
            .expect("record");
    }

    assert!(
        limiter
            .retry_after("a", 1_000 + SOURCE_POLICY.window_ms + 1)
            .await
            .expect("read")
            .is_none()
    );
}

#[tokio::test]
async fn password_failures_from_different_sources_share_one_budget() {
    let limiter = limiter().await;
    let now = 1_000_000;
    for source in ["a", "b", "c"] {
        limiter
            .record_failure(source, Factor::Password, now)
            .await
            .expect("record");
    }

    let wait = limiter
        .password_retry_after(now)
        .await
        .expect("read")
        .expect("throttled");
    assert_eq!(wait.as_millis(), 15 * 60_000);
    assert!(limiter.retry_after("a", now).await.expect("read").is_none());
}

#[tokio::test]
async fn passkey_failures_do_not_spend_the_password_budget() {
    let limiter = limiter().await;
    for _ in 0..3 {
        limiter
            .record_failure("a", Factor::Passkey, 1_000)
            .await
            .expect("record");
    }

    assert!(
        limiter
            .password_retry_after(1_000)
            .await
            .expect("read")
            .is_none()
    );
}

#[tokio::test]
async fn the_password_budget_recovers_after_the_delay() {
    let limiter = limiter().await;
    for _ in 0..3 {
        limiter
            .record_failure("a", Factor::Password, 1_000)
            .await
            .expect("record");
    }

    assert!(
        limiter
            .password_retry_after(1_000 + 15 * MINUTE)
            .await
            .expect("read")
            .is_none()
    );
}
