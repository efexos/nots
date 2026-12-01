//! Endpoint methods grouped by the market-data domain.

mod download;
mod floorsheet;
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
