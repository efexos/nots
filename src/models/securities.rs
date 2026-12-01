//! Security list and individual security detail response models.

use serde::{Deserialize, Serialize};

/// Summary information for one listed security.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityInfo {
    /// Exchange security identifier.
    pub id: u64,
    /// Security ticker symbol.
    pub symbol: String,
    /// Full security name.
    pub security_name: String,
    /// Alternate display name provided by the service.
    pub name: String,
    /// Service-defined active/inactive status.
    pub active_status: String,
}

/// Securities returned by a security-list query.
pub type SecurityListResponse = Vec<SecurityInfo>;

/// Descriptive fields for an individual security.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityData {
    /// Service-defined active/inactive status.
    pub active_status: String,
    /// Contact email supplied by the service.
    pub email: String,
    /// Security identifier.
    pub id: u32,
    /// Service-defined permission-to-trade status.
    pub permitted_to_trade: String,
    /// Sector associated with the security.
    pub sector: String,
    /// Full security name.
    pub security_name: String,
    /// Security ticker symbol.
    pub symbol: String,
}

/// Market statistics associated with an individual security.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityMarketStats {
    /// Business date of the statistics.
    pub business_date: String,
    /// Closing price, when reported.
    pub close_price: Option<f64>,
    /// 52-week high.
    pub fifty_two_week_high: f64,
    /// 52-week low.
    pub fifty_two_week_low: f64,
    /// High price for the business date.
    pub high_price: f64,
    /// Most recent traded price.
    pub last_traded_price: f64,
    /// Time of the last service update.
    pub last_updated_date_time: String,
    /// Low price for the business date.
    pub low_price: f64,
    /// Opening price for the business date.
    pub open_price: f64,
    /// Previous closing price.
    pub previous_close: f64,
    /// Security identifier represented as a string by the service.
    pub security_id: String,
    /// Total volume traded.
    pub total_trade_quantity: u64,
    /// Total number of trades.
    pub total_trades: u64,
}

/// Combined descriptive and market-statistic response for a security.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityDetails {
    /// Security identity and trading metadata.
    pub security_data: SecurityData,
    /// Current market statistics for the security.
    pub security_mcs_data: SecurityMarketStats,
}
