//! Order-book depth endpoint.

use crate::{Client, ClientError, models::market_depth::MarketDepthResponse};

/// Builds the standard or odd-lot (`marketdepth-ol`) order-book path for `security_id`.
fn market_depth_path(alternate_order_book: bool, security_id: u64) -> String {
    let endpoint = if alternate_order_book {
        "marketdepth-ol"
    } else {
        "marketdepth"
    };
    format!("/api/nots/nepse-data/{endpoint}/{security_id}")
}

impl Client {
    /// Returns the bid and ask book for a security.
    ///
    /// Set `alternate_order_book` to use the exchange's `marketdepth-ol` route.
    pub async fn market_depth(
        &self,
        alternate_order_book: bool,
        security_id: u64,
    ) -> Result<MarketDepthResponse, ClientError> {
        self.get(
            &market_depth_path(alternate_order_book, security_id),
            Some(&format!("/marketdepth/{security_id}")),
        )
        .await
    }
}
