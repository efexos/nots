//! Errors returned by the client and its endpoint methods.

use std::error::Error;
use std::fmt;
use std::time::Duration;

use super::auth::WasmError;
use super::date::DateError;

/// Failures that can occur while authenticating, requesting, decoding, or saving data.
#[derive(Debug)]
#[non_exhaustive]
pub enum ClientError {
    /// HTTP transport, TLS, timeout, status, or response decoding failure.
    HttpError(reqkit::HttpError),
    /// User-agent generation failure.
    UserAgentError(ua::AgentError),
    /// Persisted session load or save failure.
    PersistError(persistx::PersistError),
    /// Cryptographic or key-store failure while protecting persisted session state.
    Crypto(keycrypt::CryptoError),
    /// The service rejected the current credentials (`401`).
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
    /// A spawned concurrent task or blocking worker failed to join.
    TaskJoin(tokio::task::JoinError),
    /// The server's market status ID was outside the supported verification seed table.
    InvalidVerificationSeed(i64),
}

impl ClientError {
    /// Returns `true` if the error represents an authentication rejection (`401`).
    #[must_use]
    pub const fn is_unauthorized(&self) -> bool {
        matches!(self, Self::Unauthorized)
    }

    /// Returns `true` if the underlying HTTP operation timed out.
    #[must_use]
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::HttpError(err) if err.is_timeout())
    }

    /// Returns the HTTP [`reqkit::StatusCode`] when this error originated from a non-2xx response.
    #[must_use]
    pub fn status(&self) -> Option<reqkit::StatusCode> {
        match self {
            Self::HttpError(err) => err.status(),
            Self::Unauthorized => Some(reqkit::StatusCode::UNAUTHORIZED),
            _ => None,
        }
    }

    /// Returns the parsed `Retry-After` duration when supplied by an HTTP status error.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::HttpError(err) => err.retry_after(),
            _ => None,
        }
    }

    /// Returns `true` if retrying a read-only request may succeed.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::HttpError(err) => {
                err.is_retryable()
                    || matches!(err, reqkit::HttpError::Client(_) | reqkit::HttpError::Hyper(_))
                    || err
                        .status()
                        .is_some_and(|s| matches!(s.as_u16(), 404 | 408 | 429 | 500..=599))
            }
            _ => false,
        }
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HttpError(err) => fmt::Display::fmt(err, f),
            Self::UserAgentError(err) => fmt::Display::fmt(err, f),
            Self::PersistError(err) => fmt::Display::fmt(err, f),
            Self::Crypto(err) => fmt::Display::fmt(err, f),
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
            Self::Crypto(err) => Some(err),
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

impl From<keycrypt::CryptoError> for ClientError {
    fn from(err: keycrypt::CryptoError) -> Self {
        Self::Crypto(err)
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
