//! Persisted credentials and session metadata shared by client clones.

use serde::{Deserialize, Serialize};

/// Serializable client session state persisted between runs via `persistx`.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct SessionState {
    /// Reconstructed bearer token sent in the `Authorization: Salter <token>` header.
    pub(crate) access_token: String,
    /// Reconstructed refresh token used to renew expired access tokens.
    pub(crate) refresh_token: String,
    /// Salts returned by the most recent authentication or refresh response.
    pub(crate) salts: [i32; 5],
    /// Salts from the initial proof response, used in POST body verification codes.
    pub(crate) proof_salts: [i32; 5],
    /// Server-reported timestamp from the last authentication/refresh response.
    pub(crate) timestamp: u64,
    /// Display flag returned by the authentication endpoint.
    pub(crate) is_display_active: bool,
    /// Optional popup document identifier returned by the authentication endpoint.
    pub(crate) popup_doc_for: Option<String>,
    /// Persisted `User-Agent` header value generated once per state file.
    pub(crate) agent: String,
    /// Market-open status identifier used as the lookup index into `POST_CODE_SEEDS`.
    pub(crate) verification_seed_index: usize,
}
