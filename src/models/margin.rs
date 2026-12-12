//! Margin trading report response models.

use serde::{Deserialize, Serialize};

use crate::models::pagination::PageResponse;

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
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarginTradesReportResponse {
    /// Aggregate amount invested across all margin trades in the report.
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
}
