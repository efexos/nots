//! Unofficial asynchronous Rust client for Nepal Stock Exchange (NEPSE) market data and notices.
//!
//! The public surface consists of [`Client`], its typed endpoint methods, [`ClientError`],
//! [`WasmError`], and the response types in [`models`]. [`Client`] clones share authentication
//! state, the cached WebAssembly module, and the underlying HTTPS connection pool, allowing
//! concurrent requests without repeating initial authentication.
//!
//! # Disclaimer
//!
//! `nots` is an independent, unofficial project created strictly for **educational and research
//! purposes**. It is **not affiliated with, endorsed by, sponsored by, or connected to Nepal Stock
//! Exchange Limited (NEPSE)** or any related entity.
//!
//! # TLS Certificates
//!
//! The upstream server currently presents only its leaf TLS certificate without sending its
//! intermediate CA certificate (`GeoTrust TLS RSA CA G1`). Because `nots` uses strict OS-verified
//! TLS, platforms or environments that do not resolve missing intermediates via AIA may require
//! installing the bundled intermediate certificate from the repository's `certs/` directory.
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

mod api;
mod client;

/// Typed request and response models used by the exchange API.
pub mod models;

pub use client::{Client, ClientError, DateError, WasmError};
