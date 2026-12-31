//! Daily trade-statistics response models.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, de};

/// Deserializes an integer field that may arrive as `null` into `0`.
fn deserialize_null_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<u64>::deserialize(deserializer)?.unwrap_or(0))
}

/// Deserializes a string, integer, or `null` identifier directly into a `String` without
/// `#[serde(untagged)]` buffering overhead.
fn deserialize_null_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    struct StringOrNumVisitor;

    impl de::Visitor<'_> for StringOrNumVisitor {
        type Value = String;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a string, integer, or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(String::new())
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(String::new())
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(v.to_owned())
        }

        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            Ok(v)
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }
    }

    deserializer.deserialize_any(StringOrNumVisitor)
}

/// Daily trading statistics for one security.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyTradeStat {
    /// Security identifier returned by the service.
    #[serde(default, deserialize_with = "deserialize_null_string")]
    pub security_id: String,
    /// Full security name.
    #[serde(default, deserialize_with = "deserialize_null_string")]
    pub security_name: String,
    /// Security ticker symbol.
    #[serde(default, deserialize_with = "deserialize_null_string")]
    pub symbol: String,
    /// Exchange index identifier associated with the statistic.
    #[serde(default, deserialize_with = "deserialize_null_u64")]
    pub index_id: u64,
    /// Total quantity traded.
    #[serde(default, deserialize_with = "deserialize_null_u64")]
    pub total_trade_quantity: u64,
    /// Most recent traded price, when reported.
    #[serde(default)]
    pub last_traded_price: Option<f64>,
    /// Percentage change reported by the service, when reported.
    #[serde(default)]
    pub percentage_change: Option<f64>,
    /// Previous closing price, when reported.
    #[serde(default)]
    pub previous_close: Option<f64>,
    /// Closing price reported by the service (`null` during live market hours).
    #[serde(default)]
    pub close_price: Option<f64>,
}

/// Daily trade statistics for securities belonging to the requested index or sub-index.
pub type DailyTradeStatsResponse = Vec<DailyTradeStat>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_intraday_null_and_post_close_trade_stats() {
        let payload = r#"[
            {
                "securityId": "131",
                "securityName": "Nabil Bank Limited",
                "symbol": "NABIL",
                "indexId": 51,
                "totalTradeQuantity": null,
                "lastTradedPrice": 552.0,
                "percentageChange": null,
                "previousClose": 554.0,
                "closePrice": null
            },
            {
                "securityId": 132,
                "securityName": "Nepal Investment Mega Bank Limited",
                "symbol": "NIMB",
                "indexId": 51,
                "totalTradeQuantity": 268493,
                "lastTradedPrice": 211.0,
                "percentageChange": 0.0,
                "previousClose": 211.0,
                "closePrice": 211.0
            },
            {
                "securityId": null,
                "securityName": null,
                "symbol": null,
                "indexId": null,
                "totalTradeQuantity": null
            }
        ]"#;

        let stats: DailyTradeStatsResponse =
            serde_json::from_str(payload).expect("deserialize daily trade stats");
        assert_eq!(stats.len(), 3);
        assert_eq!(stats[0].symbol, "NABIL");
        assert_eq!(stats[0].close_price, None);
        assert_eq!(stats[0].percentage_change, None);
        assert_eq!(stats[0].total_trade_quantity, 0);
        assert_eq!(stats[1].security_id, "132");
        assert_eq!(stats[1].close_price, Some(211.0));
        assert_eq!(stats[2].security_id, "");
        assert_eq!(stats[2].index_id, 0);
    }
}
