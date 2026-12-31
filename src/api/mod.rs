//! Endpoint methods grouped by the market-data domain.

mod download;
mod floorsheet;
mod index;
mod margin;
mod market;
mod market_depth;
mod news;
mod prices;
mod securities;

use std::fmt::{Display, Write as _};

/// Zero-intermediate-allocation URL path and query-string builder.
///
/// Writes numeric and string parameters directly into one pre-allocated `String`,
/// avoiding per-parameter `.to_string()` heap allocations.
pub(crate) struct PathQueryBuilder {
    buf: String,
    has_query: bool,
}

impl PathQueryBuilder {
    /// Starts a builder from a base `path` with optional extra capacity for query parameters.
    pub(crate) fn new(base_path: &str, extra_capacity: usize) -> Self {
        let mut buf = String::with_capacity(base_path.len() + extra_capacity);
        buf.push_str(base_path);
        let has_query = base_path.contains('?');
        Self { buf, has_query }
    }

    fn push_separator(&mut self) {
        if self.has_query {
            self.buf.push('&');
        } else {
            self.buf.push('?');
            self.has_query = true;
        }
    }

    /// Appends `key=value` formatting `value` directly without intermediate allocations.
    pub(crate) fn push_display<V: Display>(&mut self, key: &str, value: V) {
        self.push_separator();
        self.buf.push_str(key);
        self.buf.push('=');
        let _ = write!(&mut self.buf, "{value}");
    }

    /// Appends `key=value` when `value` is `Some`.
    pub(crate) fn push_opt_display<V: Display>(&mut self, key: &str, value: Option<V>) {
        if let Some(value) = value {
            self.push_display(key, value);
        }
    }

    /// Appends `key=percent_encode(value)` using `reqkit`'s RFC 3986 encoder.
    pub(crate) fn push_encoded(&mut self, key: &str, value: &str) {
        self.push_separator();
        self.buf.push_str(key);
        self.buf.push('=');
        self.buf.push_str(&reqkit::codec::percent_encode(value));
    }

    /// Appends `key=percent_encode(value)` when `value` is `Some`.
    pub(crate) fn push_opt_encoded(&mut self, key: &str, value: Option<&str>) {
        if let Some(value) = value {
            self.push_encoded(key, value);
        }
    }

    /// Finishes and returns the assembled path and query string.
    pub(crate) fn finish(self) -> String {
        self.buf
    }
}

#[cfg(test)]
mod tests {
    use super::PathQueryBuilder;

    #[test]
    fn path_query_builder_preserves_order_skips_none_and_encodes() {
        let mut qb = PathQueryBuilder::new("/api/test", 32);
        qb.push_opt_display("page", Some(0u32));
        qb.push_opt_display::<u32>("size", None);
        qb.push_opt_display("securityId", Some(58u64));
        qb.push_opt_encoded("encryptedId", Some("a+b/c=1"));
        assert_eq!(
            qb.finish(),
            "/api/test?page=0&securityId=58&encryptedId=a%2Bb%2Fc%3D1"
        );

        let mut empty = PathQueryBuilder::new("/api/plain", 0);
        empty.push_opt_display::<u32>("a", None);
        assert_eq!(empty.finish(), "/api/plain");
    }
}
