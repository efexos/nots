//! Market status response types.
//!
//! Fields follow the service's JSON schema using camelCase-to-snake_case deserialization.
//! Values remain in the service's original representations so callers can handle new or
//! unknown status values without the model imposing an interpretation.

use serde::{Deserialize, Serialize};

/// Market-open status returned by the service.
///
/// The endpoint reports `is_open` as a string, so the model intentionally preserves that
/// representation rather than converting it to a boolean. `as_of` is also retained as a
/// string because its exact formatting is controlled by the service.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketOpen {
    /// Service-provided market status.
    pub is_open: String,
    /// Timestamp or date associated with the status.
    pub as_of: String,
    /// Service-provided status identifier.
    pub id: i64,
}

/// One NEPSE index snapshot returned by the index endpoint.
///
/// The service serializes these fields in camelCase; Serde maps them to the Rust field
/// names below. Optional identifiers and timestamps remain optional because the API may
/// omit them. Numeric values are preserved as reported by the service.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexSnapshot {
    /// Identifier assigned to this snapshot.
    pub id: u64,
    /// Optional audit record identifier.
    pub audit_id: Option<u64>,
    /// Optional exchange index identifier.
    pub exchange_index_id: Option<u64>,
    /// Optional server timestamp associated with snapshot generation.
    pub generated_time: Option<String>,
    /// Display name of the index.
    pub index: String,
    /// Closing value reported for the index.
    pub close: f64,
    /// Highest value reported for the snapshot period.
    pub high: f64,
    /// Lowest value reported for the snapshot period.
    pub low: f64,
    /// Previous closing value.
    pub previous_close: f64,
    /// Absolute change from the previous close, as reported by the API.
    pub change: f64,
    /// Percentage change from the previous close, as reported by the API.
    pub per_change: f64,
    /// Reported 52-week high.
    pub fifty_two_week_high: f64,
    /// Reported 52-week low.
    pub fifty_two_week_low: f64,
    /// Latest index value reported by the service.
    pub current_value: f64,
}

/// Collection of index snapshots returned by the NEPSE index endpoint.
pub type IndexSnapshotResponse = Vec<IndexSnapshot>;

/// One sector index value returned by the sector endpoint.
///
/// Service field names are camelCase in JSON and are deserialized into the snake_case
/// fields below. Values are retained as reported instead of applying client-side rounding.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectorIndex {
    /// Identifier assigned to the sector index.
    pub id: u32,
    /// Display name of the sector index.
    pub index: String,
    /// Absolute change reported for the sector index.
    pub change: f64,
    /// Percentage change reported for the sector index.
    pub per_change: f64,
    /// Latest sector index value.
    pub current_value: f64,
}

/// Collection of sector index values returned by the sector endpoint.
pub type SectorIndexResponse = Vec<SectorIndex>;

/// One intraday `(timestamp, value)` data point on a main index or sub-index graph.
///
/// Serializes and deserializes directly as the exchange's `[timestamp, value]` JSON pair,
/// where the first element is a Unix timestamp in seconds and the second is the index value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct IndexGraphPoint(
    /// Unix timestamp in seconds.
    pub i64,
    /// Index value reported at this timestamp.
    pub f64,
);

impl IndexGraphPoint {
    /// Returns the Unix timestamp in seconds for this data point.
    pub fn timestamp(self) -> i64 {
        self.0
    }

    /// Returns the index value for this data point.
    pub fn value(self) -> f64 {
        self.1
    }
}

/// Intraday graph data points returned for an index or sub-index.
pub type IndexGraphResponse = Vec<IndexGraphPoint>;

/// One security in the market's top-turnover ranking.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopTurnover {
    /// Security ticker symbol.
    pub symbol: String,
    /// Total traded value for this security.
    pub turnover: f64,
    /// Last reported closing price.
    pub closing_price: f64,
    /// Human-readable security name.
    pub security_name: String,
    /// Service security identifier.
    pub security_id: u64,
}

/// Securities ranked by traded value.
pub type TopTurnoverResponse = Vec<TopTurnover>;

/// One security in the market's top-volume ranking.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopVolume {
    /// Security ticker symbol.
    pub symbol: String,
    /// Number of shares traded.
    pub share_traded: u64,
    /// Last reported closing price.
    pub closing_price: f64,
    /// Human-readable security name.
    pub security_name: String,
    /// Service security identifier.
    pub security_id: u64,
}

/// Securities ranked by the number of shares traded.
pub type TopVolumeResponse = Vec<TopVolume>;

/// One security in the market's top-transaction ranking.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopTransaction {
    /// Service security identifier.
    pub security_id: u64,
    /// Number of transactions for the security.
    pub total_trades: u64,
    /// Most recent traded price.
    pub last_traded_price: f64,
    /// Human-readable security name.
    pub security_name: String,
    /// Security ticker symbol.
    pub symbol: String,
}

/// Securities ranked by transaction count.
pub type TopTransactionResponse = Vec<TopTransaction>;

/// One security in a top-gainer or top-loser ranking.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopGainerLoser {
    /// Security ticker symbol.
    pub symbol: String,
    /// Last traded price when reported by the service.
    pub ltp: Option<f64>,
    /// Closing price when reported by the service.
    pub cp: Option<f64>,
    /// Absolute price change when reported.
    pub point_change: Option<f64>,
    /// Percentage price change when reported.
    pub percentage_change: Option<f64>,
    /// Human-readable security name.
    pub security_name: String,
    /// Service security identifier.
    pub security_id: u64,
}

/// Securities ranked by price gain.
pub type TopGainersResponse = Vec<TopGainerLoser>;
/// Securities ranked by price loss.
pub type TopLosersResponse = Vec<TopGainerLoser>;

/// One metric in the market summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketSummary {
    /// Service-provided metric name or description.
    pub detail: String,
    /// Value associated with the metric.
    pub value: f64,
}

/// Current market summary metrics.
pub type MarketSummaryResponse = Vec<MarketSummary>;

/// Aggregate trading totals for one sector and business date.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectorSummary {
    /// Business date represented by this summary.
    pub business_date: String,
    /// Sector display name.
    pub sector_name: String,
    /// Total traded value for the sector.
    pub turn_over_values: f64,
    /// Total traded volume for the sector.
    pub turn_over_volume: u64,
    /// Number of transactions for the sector.
    pub total_transaction: u64,
}

/// Sector summary rows returned for a business date.
pub type SectorSummaryResponse = Vec<SectorSummary>;

/// Aggregate market totals for one business date.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketSummaryHistory {
    /// Business date represented by this summary.
    pub business_date: String,
    /// Total traded value.
    pub total_turnover: f64,
    /// Total volume of shares traded.
    pub total_traded_shares: u64,
    /// Total transaction count.
    pub total_transactions: u64,
    /// Number of distinct securities traded.
    pub traded_scrips: u32,
}

/// Historical aggregate market summaries.
pub type MarketSummaryHistoryResponse = Vec<MarketSummaryHistory>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_open_deserializes() {
        let json = r#"{"isOpen":"CLOSE","asOf":"2026-12-11T15:00:00","id":80}"#;
        let parsed: MarketOpen = serde_json::from_str(json).expect("valid MarketOpen JSON");
        assert_eq!(parsed.is_open, "CLOSE");
        assert_eq!(parsed.as_of, "2026-12-11T15:00:00");
        assert_eq!(parsed.id, 80);
    }

    #[test]
    fn index_graph_point_round_trips() {
        let json = "[[1796965500,2595.78],[1796966100,2596.53]]";
        let points: IndexGraphResponse =
            serde_json::from_str(json).expect("valid IndexGraphResponse JSON");
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].timestamp(), 1796965500);
        assert_eq!(points[0].value(), 2595.78);
        assert_eq!(serde_json::to_string(&points).expect("serialize"), json);
    }
}
