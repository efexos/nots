//! Bid/ask order-book models returned by the market-depth endpoint.

use serde::{Deserialize, Serialize};

/// One order-book price level in a market-depth response.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketDepthEntry {
    /// Whether the entry is marked as a buy level.
    pub buy: bool,
    /// Numeric buy-side indicator supplied by the exchange.
    pub is_buy: u8,
    /// Limit price for orders at this level.
    pub order_book_order_price: f64,
    /// Number of orders at this level.
    pub order_count: u32,
    /// Aggregate quantity at this level.
    pub quantity: u64,
    /// Whether the entry is marked as a sell level.
    pub sell: bool,
    /// Security identifier associated with the level.
    pub stock_id: u64,
}

/// Buy and sell levels in an order book.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketDepth {
    /// Bid-side order levels.
    pub buy_market_depth_list: Vec<MarketDepthEntry>,
    /// Ask-side order levels.
    pub sell_market_depth_list: Vec<MarketDepthEntry>,
}

/// Full market-depth response for one security.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketDepthResponse {
    /// Bid and ask price levels.
    pub market_depth: MarketDepth,
    /// Total quantity across buy levels.
    pub total_buy_qty: u64,
    /// Total quantity across sell levels.
    pub total_sell_qty: u64,
}
