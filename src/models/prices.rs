//! Daily price records returned by the exchange.

use serde::{Deserialize, Serialize};

/// Daily price summary for one security.
///
/// Price values are optional where the service may omit them, for example when no trade
/// occurred during the requested business date.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyPrice {
    /// Optional record identifier.
    pub id: Option<u64>,
    /// Business date represented by the record.
    pub business_date: String,
    /// Exchange security identifier.
    pub security_id: u64,
    /// Security ticker symbol.
    pub symbol: String,
    /// Full security name.
    pub security_name: String,
    /// Opening price, when reported.
    pub open_price: Option<f64>,
    /// Highest price, when reported.
    pub high_price: Option<f64>,
    /// Lowest price, when reported.
    pub low_price: Option<f64>,
    /// Closing price, when reported.
    pub close_price: Option<f64>,
    /// Total quantity traded during the business date.
    pub total_traded_quantity: u64,
    /// Total traded value, when reported.
    pub total_traded_value: Option<f64>,
    /// Previous business day's closing price, when reported.
    pub previous_day_close_price: Option<f64>,
    /// 52-week high, when reported.
    pub fifty_two_week_high: Option<f64>,
    /// 52-week low, when reported.
    pub fifty_two_week_low: Option<f64>,
    /// Last update time supplied by the service.
    pub last_updated_time: String,
    /// Price associated with the last update, when reported.
    pub last_updated_price: Option<f64>,
    /// Total number of trades.
    pub total_trades: u64,
    /// Average traded price, when reported.
    pub average_traded_price: Option<f64>,
    /// Market capitalization, when reported.
    pub market_capitalization: Option<f64>,
}
