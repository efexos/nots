//! Authentication response data returned by the exchange API.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Authentication response returned by the service.
///
/// Token values are transformed using the response's five salts before being stored in
/// client state. Serde maps the remote camelCase field names (such as `serverTime`) to
/// these snake_case Rust fields.
///
/// [`fmt::Debug`] redacts sensitive token and salt fields so credentials are not leaked in logs.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthResponse {
    /// Server-provided timestamp.
    pub server_time: u64,
    /// Optional combined salt value.
    #[serde(default)]
    pub salt: String,
    /// Access token returned by the service.
    pub access_token: String,
    /// Token type, when present in the response.
    #[serde(default)]
    pub token_type: String,
    /// Refresh token returned by the service.
    pub refresh_token: String,
    /// First token reconstruction salt.
    pub salt1: i32,
    /// Second token reconstruction salt.
    pub salt2: i32,
    /// Third token reconstruction salt.
    pub salt3: i32,
    /// Fourth token reconstruction salt.
    pub salt4: i32,
    /// Fifth token reconstruction salt.
    pub salt5: i32,
    /// Whether the service display is active, when provided.
    #[serde(default)]
    pub is_display_active: bool,
    /// Optional document identifier for a service popup.
    #[serde(default)]
    pub popup_doc_for: Option<String>,
}

impl fmt::Debug for AuthResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthResponse")
            .field("server_time", &self.server_time)
            .field("token_type", &self.token_type)
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("is_display_active", &self.is_display_active)
            .field("popup_doc_for", &self.popup_doc_for)
            .finish_non_exhaustive()
    }
}
