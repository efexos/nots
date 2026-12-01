//! Persisted credentials and session metadata shared by client clones.

use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct SessionState {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) salts: [i32; 5],
    pub(crate) proof_salts: [i32; 5],
    pub(crate) timestamp: u64,
    pub(crate) is_display_active: bool,
    pub(crate) popup_doc_for: Option<String>,
    pub(crate) agent: String,
    pub(crate) verification_seed_index: usize,
}
