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

/// Builds a query string from present parameters, preserving their supplied order.
pub(crate) fn build_query(params: &[(&str, Option<&str>)]) -> String {
    let mut query = String::new();

    for (key, value) in params {
        if let Some(value) = value {
            if !query.is_empty() {
                query.push('&');
            }
            query.push_str(key);
            query.push('=');
            query.push_str(value);
        }
    }

    query
}

#[cfg(test)]
mod tests {
    use super::build_query;

    #[test]
    fn build_query_preserves_order_and_skips_none() {
        let query = build_query(&[
            ("page", Some("0")),
            ("size", None),
            ("securityId", Some("58")),
            ("businessDate", None),
        ]);
        assert_eq!(query, "page=0&securityId=58");
        assert_eq!(build_query(&[("a", None), ("b", None)]), "");
    }
}
