//! Floorsheet records, pagination results, and query options.

use std::fmt;

use serde::{Deserialize, Serialize, de};

use crate::models::pagination::PageResponse;

/// One executed trade listed in the exchange floorsheet.
///
/// Field names are mapped from the service's camelCase JSON representation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FloorsheetTrade {
    /// Unique contract identifier.
    pub contract_id: u64,
    /// Traded security's ticker symbol.
    pub stock_symbol: String,
    /// Buyer member identifier, if supplied.
    pub buyer_member_id: Option<String>,
    /// Seller member identifier, if supplied.
    pub seller_member_id: Option<String>,
    /// Number of shares in the contract.
    pub contract_quantity: u64,
    /// Price per share for the contract.
    pub contract_rate: f64,
    /// Total contract value.
    pub contract_amount: f64,
    /// Business date of the trade.
    pub business_date: String,
    /// Trade-book identifier.
    pub trade_book_id: u64,
    /// Security identifier used by the exchange.
    pub stock_id: u64,
    /// Buyer broker name, when present.
    pub buyer_broker_name: Option<String>,
    /// Seller broker name, when present.
    pub seller_broker_name: Option<String>,
    /// Time associated with the trade.
    pub trade_time: String,
    /// Full security name.
    pub security_name: String,
}

/// Wrapper deserializing an integer or integral float directly into `u64` without buffering.
struct WholeU64(u64);

impl<'de> Deserialize<'de> for WholeU64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        struct WholeU64Visitor;

        impl de::Visitor<'_> for WholeU64Visitor {
            type Value = WholeU64;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a non-negative whole number within u64 range")
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                Ok(WholeU64(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                u64::try_from(value)
                    .map(WholeU64)
                    .map_err(|_| E::custom("expected a non-negative whole number within u64 range"))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                if value.is_finite()
                    && value >= 0.0
                    && value.fract() == 0.0
                    && value < 18_446_744_073_709_551_616.0
                {
                    Ok(WholeU64(value as u64))
                } else {
                    Err(E::custom(
                        "expected a non-negative whole number within u64 range",
                    ))
                }
            }
        }

        deserializer.deserialize_any(WholeU64Visitor)
    }
}

/// Summary and paginated trade rows returned by the floorsheet endpoint.
///
/// The endpoint can return either this object or an empty JSON array. The custom streaming
/// [`Deserialize`] implementation maps an empty array to a zero-valued summary with an empty
/// page directly without intermediate AST buffering.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FloorsheetResponse {
    /// Sum of contract amounts in the response.
    pub total_amount: f64,
    /// Total traded quantity reported by the endpoint.
    pub total_qty: u64,
    /// Paged floorsheet rows and pagination metadata.
    pub floorsheets: PageResponse<FloorsheetTrade>,
    /// Total number of trades reported by the endpoint.
    pub total_trades: u64,
}

impl<'de> Deserialize<'de> for FloorsheetResponse {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        enum Field {
            TotalAmount,
            TotalQty,
            Floorsheets,
            TotalTrades,
            Ignore,
        }

        impl<'de> Deserialize<'de> for Field {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: de::Deserializer<'de>,
            {
                struct FieldVisitor;

                impl de::Visitor<'_> for FieldVisitor {
                    type Value = Field;

                    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                        formatter.write_str("a floorsheet response field name")
                    }

                    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                        Ok(match value {
                            "totalAmount" => Field::TotalAmount,
                            "totalQty" => Field::TotalQty,
                            "floorsheets" => Field::Floorsheets,
                            "totalTrades" => Field::TotalTrades,
                            _ => Field::Ignore,
                        })
                    }
                }

                deserializer.deserialize_identifier(FieldVisitor)
            }
        }

        struct ResponseVisitor;

        impl<'de> de::Visitor<'de> for ResponseVisitor {
            type Value = FloorsheetResponse;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a floorsheet response object or an empty array")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: de::SeqAccess<'de>,
            {
                if seq.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(de::Error::invalid_length(1, &"an empty array"));
                }
                Ok(FloorsheetResponse::default())
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: de::MapAccess<'de>,
            {
                let mut total_amount: Option<f64> = None;
                let mut total_qty: Option<u64> = None;
                let mut floorsheets: Option<PageResponse<FloorsheetTrade>> = None;
                let mut total_trades: Option<u64> = None;

                while let Some(key) = map.next_key::<Field>()? {
                    match key {
                        Field::TotalAmount => {
                            if total_amount.is_some() {
                                return Err(de::Error::duplicate_field("totalAmount"));
                            }
                            total_amount = Some(map.next_value()?);
                        }
                        Field::TotalQty => {
                            if total_qty.is_some() {
                                return Err(de::Error::duplicate_field("totalQty"));
                            }
                            total_qty = Some(map.next_value::<WholeU64>()?.0);
                        }
                        Field::Floorsheets => {
                            if floorsheets.is_some() {
                                return Err(de::Error::duplicate_field("floorsheets"));
                            }
                            floorsheets = Some(map.next_value()?);
                        }
                        Field::TotalTrades => {
                            if total_trades.is_some() {
                                return Err(de::Error::duplicate_field("totalTrades"));
                            }
                            total_trades = Some(map.next_value()?);
                        }
                        Field::Ignore => {
                            let _ = map.next_value::<de::IgnoredAny>()?;
                        }
                    }
                }

                Ok(FloorsheetResponse {
                    total_amount: total_amount
                        .ok_or_else(|| de::Error::missing_field("totalAmount"))?,
                    total_qty: total_qty.ok_or_else(|| de::Error::missing_field("totalQty"))?,
                    floorsheets: floorsheets
                        .ok_or_else(|| de::Error::missing_field("floorsheets"))?,
                    total_trades: total_trades.unwrap_or(0),
                })
            }
        }

        deserializer.deserialize_any(ResponseVisitor)
    }
}

/// Optional filters, pagination, and ordering for a floorsheet request.
///
/// Unspecified sort fields use the endpoint wrapper's defaults: contract identifier in
/// descending order. The option type is `Copy` so it can be reused for subsequent pages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FloorsheetOptions {
    /// Zero-based page number, when selecting a page.
    pub page: Option<u32>,
    /// Maximum number of rows requested per page.
    pub size: Option<u32>,
    /// Filter to one security identifier.
    pub stock_id: Option<u64>,
    /// Filter to one buyer broker identifier.
    pub buyer_broker: Option<u64>,
    /// Filter to one seller broker identifier.
    pub seller_broker: Option<u64>,
    /// Column used to order the response.
    pub sort: Option<FloorsheetSort>,
    /// Sort direction applied to the selected column.
    pub direction: Option<crate::models::pagination::SortDirection>,
}

/// Columns supported by the floorsheet sort query parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloorsheetSort {
    /// Sort by contract identifier.
    ContractId,
    /// Sort by traded quantity.
    Quantity,
    /// Sort by seller member.
    Seller,
    /// Sort by buyer member.
    Buyer,
    /// Sort by contract rate.
    Rate,
    /// Sort by contract amount.
    Amount,
    /// Sort by ticker symbol.
    Symbol,
}

impl FloorsheetSort {
    /// Returns the query-parameter field name expected by the floorsheet API.
    pub(crate) fn as_query_value(self) -> &'static str {
        match self {
            Self::ContractId => "contractId",
            Self::Quantity => "quantity",
            Self::Seller => "seller",
            Self::Buyer => "buyer",
            Self::Rate => "rate",
            Self::Amount => "amount",
            Self::Symbol => "symbol",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floorsheet_response_deserializes_object_and_total_trades() {
        let json = r#"{
            "totalAmount": 3109.0,
            "totalQty": 10.0,
            "floorsheets": {
                "content": [{
                    "contractId": 2026121104007377,
                    "stockSymbol": "GHL",
                    "buyerMemberId": "64",
                    "sellerMemberId": "45",
                    "contractQuantity": 10,
                    "contractRate": 310.9,
                    "contractAmount": 3109.0,
                    "businessDate": "2026-12-11",
                    "tradeBookId": 203764285,
                    "stockId": 2806,
                    "buyerBrokerName": "SUN SECURITIES PVT LTD",
                    "sellerBrokerName": "Imperial Securities Company Pvt. Ltd.",
                    "tradeTime": "2026-12-11T14:59:59.973926",
                    "securityName": "Ghalemdi Hydro Limited"
                }],
                "pageable": {
                    "sort": {"sorted": true, "unsorted": false, "empty": false},
                    "pageSize": 20,
                    "pageNumber": 0,
                    "offset": 0,
                    "paged": true,
                    "unpaged": false
                },
                "totalPages": 1,
                "totalElements": 1,
                "last": true,
                "number": 0,
                "size": 20,
                "numberOfElements": 1,
                "sort": {"sorted": true, "unsorted": false, "empty": false},
                "first": true,
                "empty": false
            },
            "totalTrades": 1
        }"#;

        let parsed: FloorsheetResponse =
            serde_json::from_str(json).expect("valid FloorsheetResponse JSON");
        assert_eq!(parsed.total_amount, 3109.0);
        assert_eq!(parsed.total_qty, 10);
        assert_eq!(parsed.total_trades, 1);
        assert_eq!(parsed.floorsheets.content.len(), 1);
        assert_eq!(parsed.floorsheets.content[0].stock_symbol, "GHL");
    }

    #[test]
    fn floorsheet_response_deserializes_empty_array() {
        let parsed: FloorsheetResponse =
            serde_json::from_str("[]").expect("empty array should deserialize");
        assert_eq!(parsed.total_amount, 0.0);
        assert_eq!(parsed.total_qty, 0);
        assert_eq!(parsed.total_trades, 0);
        assert!(parsed.floorsheets.empty);
        assert!(parsed.floorsheets.content.is_empty());
    }

    #[test]
    fn floorsheet_response_rejects_non_empty_array_and_fractional_total_qty() {
        assert!(serde_json::from_str::<FloorsheetResponse>("[1]").is_err());

        let json = r#"{
            "totalAmount": 100.0,
            "totalQty": 10.5,
            "floorsheets": {
                "content": [],
                "pageable": {
                    "sort": {"sorted": false, "unsorted": true, "empty": true},
                    "pageSize": 20,
                    "pageNumber": 0,
                    "offset": 0,
                    "paged": true,
                    "unpaged": false
                },
                "totalPages": 0,
                "totalElements": 0,
                "last": true,
                "number": 0,
                "size": 20,
                "numberOfElements": 0,
                "sort": {"sorted": false, "unsorted": true, "empty": true},
                "first": true,
                "empty": true
            },
            "totalTrades": 0
        }"#;

        assert!(serde_json::from_str::<FloorsheetResponse>(json).is_err());
    }
}
