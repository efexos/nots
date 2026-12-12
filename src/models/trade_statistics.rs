//! Daily trade-statistics response models.

use serde::{Deserialize, Serialize};

/// Daily trading statistics for one security.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyTradeStat {
    /// Security identifier returned by the service.
    pub security_id: String,
    /// Full security name.
    pub security_name: String,
    /// Security ticker symbol.
    pub symbol: String,
    /// Exchange index identifier associated with the statistic.
    pub index_id: u64,
    /// Total quantity traded.
    pub total_trade_quantity: u64,
    /// Most recent traded price.
    pub last_traded_price: f64,
    /// Percentage change reported by the service.
    pub percentage_change: f64,
    /// Previous closing price.
    pub previous_close: f64,
    /// Closing price reported by the service.
    pub close_price: f64,
}

/// Daily trade statistics for securities belonging to the requested index or sub-index.
pub type DailyTradeStatsResponse = Vec<DailyTradeStat>;
