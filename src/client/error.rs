//! Errors returned by the client and its endpoint methods.

use std::error::Error;
use std::fmt;

use super::auth::WasmError;
use super::date::DateError;

/// Failures that can occur while authenticating, requesting, decoding, or saving data.
#[derive(Debug)]
pub enum ClientError {
    /// HTTP transport or status failure.
    HttpError(reqkit::HttpError),
    /// User-agent generation failure.
    UserAgentError(ua::AgentError),
    /// Persisted session load or save failure.
    PersistError(persistx::PersistError),
    /// The service rejected the current credentials.
    Unauthorized,
    /// Authentication WebAssembly compilation, instantiation, or invocation failure.
    Wasm(WasmError),
    /// The server returned a successful response without a required body.
    EmptyResponseBody,
    /// Session refresh was requested without a stored refresh token.
    MissingRefreshToken,
    /// JSON parsing or model deserialization failure.
    Json(serde_json::Error),
    /// Local file-system operation failure.
    Io(std::io::Error),
    /// Business-date parsing or arithmetic failure.
    Date(DateError),
    /// A spawned concurrent page request failed to join.
    TaskJoin(tokio::task::JoinError),
    /// The server's market status ID was outside the supported verification seed table.
    InvalidVerificationSeed(i64),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HttpError(err) => fmt::Display::fmt(err, f),
            Self::UserAgentError(err) => fmt::Display::fmt(err, f),
            Self::PersistError(err) => fmt::Display::fmt(err, f),
            Self::Unauthorized => f.write_str("unauthorized"),
            Self::Wasm(err) => fmt::Display::fmt(err, f),
            Self::EmptyResponseBody => f.write_str("empty response body"),
            Self::MissingRefreshToken => f.write_str("missing refresh token"),
            Self::Json(err) => fmt::Display::fmt(err, f),
            Self::Io(err) => fmt::Display::fmt(err, f),
            Self::Date(err) => fmt::Display::fmt(err, f),
            Self::TaskJoin(err) => fmt::Display::fmt(err, f),
            Self::InvalidVerificationSeed(id) => {
                write!(f, "invalid verification seed index: {id}")
            }
        }
    }
}

impl Error for ClientError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::HttpError(err) => Some(err),
            Self::UserAgentError(err) => Some(err),
            Self::PersistError(err) => Some(err),
            Self::Wasm(err) => Some(err),
            Self::Json(err) => Some(err),
            Self::Io(err) => Some(err),
            Self::Date(err) => Some(err),
            Self::TaskJoin(err) => Some(err),
            Self::Unauthorized
            | Self::EmptyResponseBody
            | Self::MissingRefreshToken
            | Self::InvalidVerificationSeed(_) => None,
        }
    }
}

impl From<reqkit::HttpError> for ClientError {
    fn from(err: reqkit::HttpError) -> Self {
        Self::HttpError(err)
    }
}

impl From<ua::AgentError> for ClientError {
    fn from(err: ua::AgentError) -> Self {
        Self::UserAgentError(err)
    }
}

impl From<persistx::PersistError> for ClientError {
    fn from(err: persistx::PersistError) -> Self {
        Self::PersistError(err)
    }
}

impl From<WasmError> for ClientError {
    fn from(err: WasmError) -> Self {
        Self::Wasm(err)
    }
}

impl From<serde_json::Error> for ClientError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

impl From<std::io::Error> for ClientError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<DateError> for ClientError {
    fn from(err: DateError) -> Self {
        Self::Date(err)
    }
}

impl From<tokio::task::JoinError> for ClientError {
    fn from(err: tokio::task::JoinError) -> Self {
        Self::TaskJoin(err)
    }
}
