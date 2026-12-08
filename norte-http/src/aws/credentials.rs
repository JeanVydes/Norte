//! AWS credentials, and the `Debug` that keeps the secrets out of a log.
//!
//! They are the host's: Norte never reads environment variables, a credential
//! file or an instance's metadata. A host resolves them from whatever source it
//! trusts and hands them over, and a renewable source can do that per request.

use std::fmt::{Debug, Formatter};

use crate::Secret;

/// What a request is signed with: an access key, its secret, and the session
/// token of temporary credentials.
#[derive(Clone)]
pub struct AwsCredentials {
    access_key_id: String,
    secret_access_key: Secret<String>,
    session_token: Option<Secret<String>>,
}

impl AwsCredentials {
    /// Long-lived credentials: an access key and its secret.
    #[must_use]
    pub fn new(access_key_id: impl Into<String>, secret_access_key: impl Into<String>) -> Self {
        Self {
            access_key_id: access_key_id.into(),
            secret_access_key: Secret::new(secret_access_key.into()),
            session_token: None,
        }
    }

    /// The same credentials with the session token a temporary credential
    /// carries.
    #[must_use]
    pub fn with_session_token(mut self, token: impl Into<String>) -> Self {
        self.session_token = Some(Secret::new(token.into()));
        self
    }

    /// The access key id, which is not secret: it names the key.
    #[must_use]
    pub fn access_key_id(&self) -> &str {
        &self.access_key_id
    }

    /// The secret of the access key.
    #[must_use]
    pub fn secret_access_key(&self) -> &str {
        self.secret_access_key.expose()
    }

    /// The session token, for temporary credentials.
    #[must_use]
    pub fn session_token(&self) -> Option<&str> {
        self.session_token
            .as_ref()
            .map(|token| token.expose().as_str())
    }
}

/// Reports the access key id only: the secret and the session token are what a
/// log must never hold.
impl Debug for AwsCredentials {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AwsCredentials")
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &self.secret_access_key)
            .field("session_token", &self.session_token)
            .finish()
    }
}
