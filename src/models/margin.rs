//! Margin trading report response models.

use serde::{Deserialize, Deserializer, Serialize};

use crate::models::pagination::PageResponse;

/// Deserializes a JSON `null` float field into `0.0`.
fn deserialize_nullable_f64<'de, D>(deserializer: D) -> Result<f64, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<f64>::deserialize(deserializer)?.unwrap_or(0.0))
}

/// One security row in the margin trades report.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarginTradeReport {
    /// Report entry identifier.
    pub id: u64,
    /// Total margin quantity for the security.
    pub quantity: u64,
    /// Security ticker symbol.
    pub symbol: String,
    /// Full security name.
    pub security_name: String,
    /// Share classification (for example, `"Ordinary"`).
    pub share_type: String,
    /// Total amount invested for this security.
    pub amount_invested: f64,
    /// Business date represented by the report row (`YYYY-MM-DD`).
    pub business_date: String,
}

/// Paginated margin trades report response including aggregate investment total.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarginTradesReportResponse {
    /// Aggregate amount invested across all margin trades in the report.
    #[serde(default, deserialize_with = "deserialize_nullable_f64")]
    pub total_amount_invested: f64,
    /// Paginated margin trade entries and pagination metadata.
    #[serde(flatten)]
    pub page: PageResponse<MarginTradeReport>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margin_trades_report_deserializes_flattened_page() {
        let json = r#"{
            "content": [{
                "id": 963,
                "quantity": 68810,
                "symbol": "ADBL",
                "securityName": "Agriculture Development Bank Limited",
                "shareType": "Ordinary",
                "amountInvested": 17835086.23,
                "businessDate": "2026-12-10"
            }],
            "pageable": {
                "sort": {"sorted": false, "unsorted": true, "empty": true},
                "pageSize": 20,
                "pageNumber": 0,
                "offset": 0,
                "paged": true,
                "unpaged": false
            },
            "totalAmountInvested": 183190514.25,
            "totalPages": 4,
            "totalElements": 76,
            "last": false,
            "number": 0,
            "size": 20,
            "numberOfElements": 20,
            "sort": {"sorted": false, "unsorted": true, "empty": true},
            "first": true,
            "empty": false
        }"#;

        let parsed: MarginTradesReportResponse =
            serde_json::from_str(json).expect("valid MarginTradesReportResponse JSON");
        assert_eq!(parsed.total_amount_invested, 183190514.25);
        assert_eq!(parsed.page.total_pages, 4);
        assert_eq!(parsed.page.total_elements, 76);
        assert_eq!(parsed.page.content.len(), 1);
        assert_eq!(parsed.page.content[0].symbol, "ADBL");
    }

    #[test]
    fn margin_trades_report_handles_null_or_missing_total_and_default() {
        let null_total = r#"{
            "content": [],
            "pageable": {
                "sort": {"sorted": false, "unsorted": true, "empty": true},
                "pageSize": 20,
                "pageNumber": 0,
                "offset": 0,
                "paged": true,
                "unpaged": false
            },
            "totalAmountInvested": null,
            "totalPages": 0,
            "totalElements": 0,
            "last": true,
            "number": 0,
            "size": 20,
            "numberOfElements": 0,
            "sort": {"sorted": false, "unsorted": true, "empty": true},
            "first": true,
            "empty": true
        }"#;
        let parsed: MarginTradesReportResponse =
            serde_json::from_str(null_total).expect("null totalAmountInvested should parse");
        assert_eq!(parsed.total_amount_invested, 0.0);
        assert!(parsed.page.empty);

        let missing_total = r#"{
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
        }"#;
        let parsed_missing: MarginTradesReportResponse =
            serde_json::from_str(missing_total).expect("missing totalAmountInvested should parse");
        assert_eq!(parsed_missing.total_amount_invested, 0.0);

        let default = MarginTradesReportResponse::default();
        assert_eq!(default.total_amount_invested, 0.0);
        assert!(default.page.empty);
        assert!(default.page.content.is_empty());
    }
}
