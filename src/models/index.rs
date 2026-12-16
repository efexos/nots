//! Index history response models.

use serde::{Deserialize, Serialize};

use crate::models::pagination::PageResponse;

/// One historical daily record for an exchange index.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexHistory {
    /// Record identifier assigned by the service.
    pub id: u64,
    /// Business date represented by the record (`YYYY-MM-DD`).
    pub business_date: String,
    /// Exchange index identifier.
    pub exchange_index_id: u64,
    /// Closing value reported for the index.
    pub closing_index: f64,
    /// Opening value reported for the index.
    pub open_index: f64,
    /// Highest value reported for the index.
    pub high_index: f64,
    /// Lowest value reported for the index.
    pub low_index: f64,
    /// Reported 52-week high.
    pub fifty_two_week_high: f64,
    /// Reported 52-week low.
    pub fifty_two_week_low: f64,
    /// Total traded value for the index.
    pub turnover_value: f64,
    /// Total traded share volume for the index.
    pub turnover_volume: u64,
    /// Total number of transactions for the index.
    pub total_transaction: u64,
    /// Absolute change from the previous close.
    pub abs_change: f64,
    /// Percentage change from the previous close.
    pub percentage_change: f64,
}

/// Paginated index history response.
pub type IndexHistoryResponse = PageResponse<IndexHistory>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_history_response_deserializes() {
        let json = r#"{
            "content": [
                {
                    "id": 67623,
                    "businessDate": "2026-04-08",
                    "exchangeIndexId": 58,
                    "closingIndex": 2802.52,
                    "openIndex": 2772.81,
                    "highIndex": 2802.52,
                    "lowIndex": 2766.99,
                    "fiftyTwoWeekHigh": 3002.07,
                    "fiftyTwoWeekLow": 2487.17,
                    "turnoverValue": 8153020396.2,
                    "turnoverVolume": 16620309,
                    "totalTransaction": 96211,
                    "absChange": 45.12,
                    "percentageChange": 1.63
                },
                {
                    "id": 67606,
                    "businessDate": "2026-04-07",
                    "exchangeIndexId": 58,
                    "closingIndex": 2757.4,
                    "openIndex": 2762.73,
                    "highIndex": 2794.94,
                    "lowIndex": 2743.36,
                    "fiftyTwoWeekHigh": 3002.07,
                    "fiftyTwoWeekLow": 2487.17,
                    "turnoverValue": 6602483178.6,
                    "turnoverVolume": 15353208,
                    "totalTransaction": 79936,
                    "absChange": -2.61,
                    "percentageChange": -0.09
                }
            ],
            "pageable": {
                "sort": {
                    "sorted": false,
                    "unsorted": true,
                    "empty": true
                },
                "pageSize": 20,
                "pageNumber": 8,
                "offset": 160,
                "paged": true,
                "unpaged": false
            },
            "totalPages": 12,
            "totalElements": 230,
            "last": false,
            "number": 8,
            "size": 20,
            "numberOfElements": 20,
            "sort": {
                "sorted": false,
                "unsorted": true,
                "empty": true
            },
            "first": false,
            "empty": false
        }"#;

        let parsed: IndexHistoryResponse =
            serde_json::from_str(json).expect("valid IndexHistoryResponse JSON");
        assert_eq!(parsed.content.len(), 2);
        assert_eq!(parsed.total_pages, 12);
        assert_eq!(parsed.total_elements, 230);
        assert_eq!(parsed.number, 8);
        assert_eq!(parsed.size, 20);
        assert_eq!(parsed.pageable.offset, 160);

        let first = &parsed.content[0];
        assert_eq!(first.id, 67623);
        assert_eq!(first.business_date, "2026-04-08");
        assert_eq!(first.exchange_index_id, 58);
        assert_eq!(first.closing_index, 2802.52);
        assert_eq!(first.open_index, 2772.81);
        assert_eq!(first.high_index, 2802.52);
        assert_eq!(first.low_index, 2766.99);
        assert_eq!(first.fifty_two_week_high, 3002.07);
        assert_eq!(first.fifty_two_week_low, 2487.17);
        assert_eq!(first.turnover_value, 8153020396.2);
        assert_eq!(first.turnover_volume, 16620309);
        assert_eq!(first.total_transaction, 96211);
        assert_eq!(first.abs_change, 45.12);
        assert_eq!(first.percentage_change, 1.63);

        let second = &parsed.content[1];
        assert_eq!(second.abs_change, -2.61);
        assert_eq!(second.percentage_change, -0.09);
    }
}
