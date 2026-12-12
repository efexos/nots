//! Floorsheet records, pagination results, and query options.

use serde::{Deserialize, Serialize};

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

/// Summary and paginated trade rows returned by the floorsheet endpoint.
///
/// The endpoint can return either this object or an empty JSON array. The custom
/// deserializer maps an empty array to a zero-valued summary with an empty page.
#[derive(Debug, Clone, Serialize)]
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
        D: serde::Deserializer<'de>,
    {
        fn deserialize_u64_from_number<'de, D>(deserializer: D) -> Result<u64, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            #[derive(Deserialize)]
            #[serde(untagged)]
            enum Number {
                Integer(u64),
                Float(f64),
            }

            match Number::deserialize(deserializer)? {
                Number::Integer(value) => Ok(value),
                Number::Float(value)
                    if value.is_finite()
                        && value >= 0.0
                        && value.fract() == 0.0
                        && value < 18_446_744_073_709_551_616.0 =>
                {
                    Ok(value as u64)
                }
                Number::Float(_) => Err(serde::de::Error::custom(
                    "expected a non-negative whole number within u64 range",
                )),
            }
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ObjectResponse {
            total_amount: f64,
            #[serde(deserialize_with = "deserialize_u64_from_number")]
            total_qty: u64,
            floorsheets: PageResponse<FloorsheetTrade>,
            #[serde(default)]
            total_trades: u64,
        }

        struct EmptyArray;

        impl<'de> Deserialize<'de> for EmptyArray {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct EmptyArrayVisitor;

                impl<'de> serde::de::Visitor<'de> for EmptyArrayVisitor {
                    type Value = EmptyArray;

                    fn expecting(
                        &self,
                        formatter: &mut std::fmt::Formatter<'_>,
                    ) -> std::fmt::Result {
                        formatter.write_str("an empty array")
                    }

                    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
                    where
                        A: serde::de::SeqAccess<'de>,
                    {
                        if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                            return Err(serde::de::Error::invalid_length(1, &self));
                        }
                        Ok(EmptyArray)
                    }
                }

                deserializer.deserialize_seq(EmptyArrayVisitor)
            }
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Response {
            Object(ObjectResponse),
            Empty(EmptyArray),
        }

        match Response::deserialize(deserializer)? {
            Response::Object(response) => Ok(Self {
                total_amount: response.total_amount,
                total_qty: response.total_qty,
                floorsheets: response.floorsheets,
                total_trades: response.total_trades,
            }),
            Response::Empty(_) => Ok(Self {
                total_amount: 0.0,
                total_qty: 0,
                floorsheets: PageResponse::default(),
                total_trades: 0,
            }),
        }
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
    fn floorsheet_response_rejects_fractional_total_qty() {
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
