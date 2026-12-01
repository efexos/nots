//! Asynchronous client for Nepal Stock Exchange market data.
//!
//! The public surface consists of [`Client`], its typed endpoint methods, and the response
//! types in [`models`]. Client clones share authentication and transport state, allowing
//! concurrent requests without repeating initial authentication.

mod api;
mod client;

/// Typed request and response models used by the exchange API.
pub mod models;

pub use client::{Client, ClientError};
