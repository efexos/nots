//! Errors returned by the client and its endpoint methods.

use super::auth::WasmError;

/// Failures that can occur while authenticating, requesting, decoding, or saving data.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// HTTP transport or status failure.
    #[error(transparent)]
    HttpError(#[from] reqkit::HttpError),
    /// User-agent generation failure.
    #[error(transparent)]
    UserAgentError(#[from] ua::AgentError),
    /// Persisted session load or save failure.
    #[error(transparent)]
    PersistError(#[from] persistx::PersistError),
    /// The service rejected the current credentials.
    #[error("unauthorized")]
    Unauthorized,
    /// Authentication WebAssembly compilation, instantiation, or invocation failure.
    #[error(transparent)]
    Wasm(#[from] WasmError),
    /// The server returned a successful response without a required body.
    #[error("empty response body")]
    EmptyResponseBody,
    /// Session refresh was requested without a stored refresh token.
    #[error("missing refresh token")]
    MissingRefreshToken,
    /// JSON parsing or model deserialization failure.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// Local file-system operation failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// Business-date parsing or arithmetic failure.
    #[error(transparent)]
    Date(#[from] jiff::Error),
    /// A spawned concurrent page request failed to join.
    #[error(transparent)]
    TaskJoin(#[from] tokio::task::JoinError),
    /// The server's market status ID was outside the supported verification seed table.
    #[error("invalid verification seed index: {0}")]
    InvalidVerificationSeed(i64),
}
