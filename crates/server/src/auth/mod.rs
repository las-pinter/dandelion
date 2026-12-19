//! Single-owner authentication: passkey and password login, sessions, setup.
//!
//!
//! The process is reachable only on loopback, and `tailscale serve` puts it on
//! the tailnet. Every state-changing API request must come from the resolved
//! public origin, and every protected route needs a live session cookie.

pub mod ceremony;
pub mod middleware;
pub mod origin;
pub mod password;
pub mod rate_limit;
pub mod routes;
pub mod session;
pub mod store;
pub mod token;

use std::sync::Arc;

use sqlx::SqlitePool;
use thiserror::Error;
use tokio::sync::{Mutex, broadcast};
use webauthn_rs::prelude::{Webauthn, WebauthnBuilder};

use self::{
    ceremony::CeremonyStore,
    origin::{OriginError, PublicOrigin},
    rate_limit::RateLimiter,
    session::{SESSION_TTL_MS, TOUCH_AFTER_MS, sliding_expiry},
    store::{AuthStore, SessionRecord, StoreError},
    token::{TokenError, hash_token, random_token},
};

/// Setup links expire after fifteen minutes.
pub const SETUP_TOKEN_TTL_MS: i64 = 15 * 60 * 1000;

/// Buffered revocation signals before a lagging socket is closed.
const REVOCATION_CAPACITY: usize = 64;

/// A signal that live WebSocket sessions must be closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revocation {
    /// One session, identified by its token hash.
    Session(String),
    /// Every session of one user.
    User(String),
}

/// Authentication failures.
#[derive(Debug, Error)]
pub enum AuthError {
    /// The public origin could not be resolved or validated.
    #[error(transparent)]
    Origin(#[from] OriginError),
    /// The database rejected an operation.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Random bytes or hashing failed.
    #[error(transparent)]
    Token(#[from] TokenError),
    /// `webauthn-rs` rejected the relying-party configuration.
    #[error("cannot configure WebAuthn: {0}")]
    Webauthn(String),
}

/// Authentication services shared by HTTP handlers.
#[derive(Debug, Clone)]
pub struct Auth {
    store: AuthStore,
    origin: PublicOrigin,
    webauthn: Webauthn,
    ceremonies: CeremonyStore,
    limiter: RateLimiter,
    password_gate: Arc<Mutex<()>>,
    revocations: broadcast::Sender<Revocation>,
}

impl Auth {
    /// Builds the services for one origin.
    pub fn new(pool: SqlitePool, origin: PublicOrigin) -> Result<Self, AuthError> {
        let webauthn = WebauthnBuilder::new(origin.rp_id(), origin.url())
            .and_then(|builder| builder.rp_name("Dandelion").build())
            .map_err(|error| AuthError::Webauthn(error.to_string()))?;
        let store = AuthStore::new(pool);
        let (revocations, _) = broadcast::channel(REVOCATION_CAPACITY);
        Ok(Self {
            limiter: RateLimiter::new(store.clone()),
            store,
            origin,
            webauthn,
            ceremonies: CeremonyStore::new(),
            password_gate: Arc::new(Mutex::new(())),
            revocations,
        })
    }

    /// Serializes password attempts. A holder checks the throttle, verifies,
    /// and records a failure before the next attempt starts, so a burst
    /// cannot slip past the budget; it also keeps argon2 to one hash at a
    /// time.
    #[must_use]
    pub fn password_gate(&self) -> &Mutex<()> {
        &self.password_gate
    }

    /// The resolved public origin.
    #[must_use]
    pub fn origin(&self) -> &PublicOrigin {
        &self.origin
    }

    /// The persistence layer.
    #[must_use]
    pub fn store(&self) -> &AuthStore {
        &self.store
    }

    /// The `WebAuthn` relying party.
    #[must_use]
    pub fn webauthn(&self) -> &Webauthn {
        &self.webauthn
    }

    /// Pending ceremony state.
    #[must_use]
    pub fn ceremonies(&self) -> &CeremonyStore {
        &self.ceremonies
    }

    /// Failed-login throttling.
    #[must_use]
    pub fn limiter(&self) -> &RateLimiter {
        &self.limiter
    }

    /// Tells live sockets that one session was revoked.
    pub fn revoke_session(&self, token_hash: &str) {
        let _ = self
            .revocations
            .send(Revocation::Session(token_hash.to_owned()));
    }

    /// Tells live sockets that every session of one user was revoked.
    pub fn revoke_user(&self, user_id: &str) {
        let _ = self.revocations.send(Revocation::User(user_id.to_owned()));
    }

    /// A receiver for revocation signals; sockets close promptly on them.
    #[must_use]
    pub fn subscribe_revocations(&self) -> broadcast::Receiver<Revocation> {
        self.revocations.subscribe()
    }

    /// Whether the owner has both a password and at least one passkey.
    pub async fn setup_complete(&self) -> Result<bool, StoreError> {
        let Some(owner) = self.store.owner().await? else {
            return Ok(false);
        };
        let has_password = owner.password_hash.is_some();
        let has_passkey = !self.store.passkeys(&owner.id).await?.is_empty();
        Ok(has_password && has_passkey)
    }

    /// Issues a fresh single-use setup token and returns it in clear text.
    ///
    /// Any older setup link stops working first, so only one link is live.
    pub async fn issue_setup_token(&self, now: i64) -> Result<String, AuthError> {
        let token = random_token()?;
        self.store.clear_setup_tokens().await?;
        self.store
            .insert_setup_token(&hash_token(&token), now, now + SETUP_TOKEN_TTL_MS)
            .await?;
        Ok(token)
    }

    /// Whether a setup token may still be used.
    pub async fn setup_token_valid(&self, token: &str, now: i64) -> Result<bool, StoreError> {
        self.store.setup_token_valid(&hash_token(token), now).await
    }

    /// Marks a setup token used; true only for this call.
    pub async fn consume_setup_token(&self, token: &str, now: i64) -> Result<bool, StoreError> {
        self.store
            .consume_setup_token(&hash_token(token), now)
            .await
    }

    /// Creates a session and returns the cookie token.
    pub async fn start_session(&self, user_id: &str, now: i64) -> Result<String, AuthError> {
        let token = random_token()?;
        self.store
            .insert_session(&hash_token(&token), user_id, now, now + SESSION_TTL_MS)
            .await?;
        Ok(token)
    }

    /// Looks up a live session from a cookie token.
    pub async fn session(
        &self,
        token: &str,
        now: i64,
    ) -> Result<Option<SessionRecord>, StoreError> {
        let Some(session) = self.store.session(&hash_token(token)).await? else {
            return Ok(None);
        };
        if session.expires_at <= now {
            if let Err(error) = self.store.delete_session(&session.token_hash).await {
                tracing::warn!(%error, "cannot delete an expired session");
            }
            return Ok(None);
        }
        Ok(Some(session))
    }

    /// Whether a session row still exists and has not expired.
    pub async fn session_live(&self, token_hash: &str, now: i64) -> Result<bool, StoreError> {
        let Some(session) = self.store.session(token_hash).await? else {
            return Ok(false);
        };
        Ok(session.expires_at > now)
    }

    /// Slides a session at most once an hour, never past its absolute cap;
    /// true when the cookie must be refreshed.
    pub async fn touch_session(
        &self,
        session: &SessionRecord,
        now: i64,
    ) -> Result<bool, StoreError> {
        if now.saturating_sub(session.last_seen_at) < TOUCH_AFTER_MS {
            return Ok(false);
        }
        self.store
            .touch_session(
                &session.token_hash,
                now,
                sliding_expiry(session.created_at, now),
            )
            .await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{Auth, Revocation, SESSION_TTL_MS, SETUP_TOKEN_TTL_MS};
    use crate::{
        auth::{origin::PublicOrigin, token::hash_token},
        storage::open_in_memory,
    };

    async fn auth() -> Auth {
        let pool = open_in_memory().await.expect("in-memory database");
        let origin = PublicOrigin::parse("https://example.test").expect("origin");
        Auth::new(pool, origin).expect("auth services")
    }

    #[tokio::test]
    async fn a_new_setup_token_invalidates_the_old_one() {
        let auth = auth().await;

        let first = auth.issue_setup_token(1).await.expect("first token");
        let second = auth.issue_setup_token(2).await.expect("second token");

        assert!(!auth.setup_token_valid(&first, 3).await.expect("check"));
        assert!(auth.setup_token_valid(&second, 3).await.expect("check"));
    }

    #[tokio::test]
    async fn setup_tokens_expire() {
        let auth = auth().await;
        let token = auth.issue_setup_token(1).await.expect("token");

        assert!(
            auth.setup_token_valid(&token, SETUP_TOKEN_TTL_MS)
                .await
                .expect("check")
        );
        assert!(
            !auth
                .setup_token_valid(&token, 1 + SETUP_TOKEN_TTL_MS)
                .await
                .expect("check")
        );
    }

    #[tokio::test]
    async fn an_expired_session_is_dropped() {
        let auth = auth().await;
        let owner = auth.store().ensure_owner(1).await.expect("owner");
        let token_hash = hash_token("expired");
        auth.store()
            .insert_session(&token_hash, &owner.id, 1, 10)
            .await
            .expect("session");

        let session = auth.session("expired", 20).await.expect("lookup");

        assert!(session.is_none());
        assert!(
            auth.store()
                .session(&token_hash)
                .await
                .expect("read")
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_session_used_every_day_still_ends_at_ninety_days() {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        let auth = auth().await;
        let owner = auth.store().ensure_owner(0).await.expect("owner");
        let token_hash = hash_token("daily");
        auth.store()
            .insert_session(&token_hash, &owner.id, 0, SESSION_TTL_MS)
            .await
            .expect("session");

        for day in 1..=89 {
            let now = day * DAY;
            let session = auth
                .session("daily", now)
                .await
                .expect("lookup")
                .expect("live before the cap");
            auth.touch_session(&session, now).await.expect("touch");
        }

        assert!(
            auth.session("daily", 90 * DAY - 1)
                .await
                .expect("lookup")
                .is_some()
        );
        assert!(
            auth.session("daily", 90 * DAY)
                .await
                .expect("lookup")
                .is_none(),
            "the absolute cap ends the session"
        );
    }

    #[tokio::test]
    async fn setup_is_incomplete_until_both_factors_exist() {
        let auth = auth().await;
        assert!(!auth.setup_complete().await.expect("check"));

        let owner = auth.store().ensure_owner(1).await.expect("owner");
        auth.store()
            .set_password(&owner.id, "$argon2id$placeholder")
            .await
            .expect("password");
        assert!(!auth.setup_complete().await.expect("check"));

        auth.store()
            .insert_passkey(&owner.id, b"credential", "{}", 1)
            .await
            .expect("passkey");
        assert!(auth.setup_complete().await.expect("check"));
    }

    #[tokio::test]
    async fn a_localhost_origin_configures_webauthn() {
        let pool = open_in_memory().await.expect("in-memory database");
        let origin = PublicOrigin::parse("http://localhost:5173").expect("origin");

        assert!(Auth::new(pool, origin).is_ok());
    }

    #[tokio::test]
    async fn session_liveness_tracks_deletion_and_expiry() {
        let auth = auth().await;
        let owner = auth.store().ensure_owner(1).await.expect("owner");
        let token_hash = hash_token("live");
        auth.store()
            .insert_session(&token_hash, &owner.id, 1, 100)
            .await
            .expect("session");

        assert!(auth.session_live(&token_hash, 50).await.expect("check"));
        assert!(!auth.session_live(&token_hash, 100).await.expect("expired"));

        auth.store()
            .delete_session(&token_hash)
            .await
            .expect("delete");
        assert!(!auth.session_live(&token_hash, 50).await.expect("deleted"));
    }

    #[tokio::test]
    async fn revocation_signals_reach_subscribers() {
        let auth = auth().await;
        let mut receiver = auth.subscribe_revocations();

        auth.revoke_session("token-hash");

        assert_eq!(
            receiver.recv().await.expect("revocation signal"),
            Revocation::Session("token-hash".to_owned())
        );
    }

    #[tokio::test]
    async fn challenges_carry_the_public_key_wrapper() {
        let auth = auth().await;
        let (challenge, _state) = auth
            .webauthn()
            .start_passkey_registration(Uuid::new_v4(), "owner", "Owner", None)
            .expect("registration challenge");

        let value = serde_json::to_value(&challenge).expect("serialize");
        let public_key = &value["publicKey"];

        assert!(public_key["challenge"].is_string());
        assert!(public_key["user"]["id"].is_string());
        assert_eq!(public_key["rp"]["name"], "Dandelion");
    }
}
