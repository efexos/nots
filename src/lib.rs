//! Unofficial asynchronous Rust client for Nepal Stock Exchange (NEPSE) market data and notices.
//!
//! The public surface consists of [`Client`], [`ClientBuilder`], typed endpoint methods,
//! [`ClientError`], [`WasmError`], [`DateError`], and the response models in [`models`].
//! [`Client`] clones share a single `Arc`-backed session cache, authentication gate,
//! precompiled WebAssembly module, encrypted persistence handle, and pooled HTTPS transport.
//!
//! # Disclaimer
//!
//! `nots` is an independent, unofficial project created strictly for **educational and research
//! purposes**. It is **not affiliated with, endorsed by, sponsored by, or connected to Nepal Stock
//! Exchange Limited (NEPSE)** or any related entity.
//!
//! # Security & Session Persistence
//!
//! Session credentials (`access_token` and `refresh_token`) are kept in zeroized, redacted
//! [`keycrypt::SecretString`] containers and persisted via [`persistx`] (`PXF2` integrity framing,
//! advisory file locking, rotating backups, and `0o600` permissions) encrypted with AES-256-GCM
//! via [`keycrypt::Vault`] backed by the OS keychain (when the default `keychain` feature is
//! enabled). Headless environments can supply an explicit [`Key`] via
//! [`ClientBuilder::encryption_key`] or opt into [`ClientBuilder::ephemeral`] in-memory sessions.
//!
//! # TLS Certificates
//!
//! The upstream server currently presents only its leaf TLS certificate without sending its
//! intermediate CA certificate (`GeoTrust TLS RSA CA G1`). Because `nots` uses strict OS-verified
//! TLS, platforms or environments that do not resolve missing intermediates via AIA may require
//! installing the bundled intermediate certificate from the repository's `certs/` directory, or
//! supplying a custom [`TlsConfig`] via [`ClientBuilder::tls_config`].
//! See the crate `README.md` for platform-specific installation instructions.
//!
//! # Quick Start
//!
//! ```rust,no_run
//! use nots::{Client, ClientError};
//!
//! #[tokio::main]
//! async fn main() -> Result<(), ClientError> {
//!     let client = Client::new().await?;
//!     let status = client.market_open().await?;
//!     println!("Market status: {} (as of {})", status.is_open, status.as_of);
//!     Ok(())
//! }
//! ```

#![warn(missing_docs)]

mod api;
mod client;

/// Typed request and response models used by the exchange API.
pub mod models;

pub use client::{Client, ClientBuilder, ClientError, DateError, WasmError};

// Re-export key configuration types used by `ClientBuilder`.
pub use keycrypt::Key;
pub use reqkit::{HttpHook, HttpProtocol, TlsConfig};
pub use ua::{GeneratedUa, Preset};
