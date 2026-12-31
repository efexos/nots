//! Security listings, individual security data, and trade statistics.

use crate::{
    Client, ClientError,
    models::{
        securities::{SecurityDetails, SecurityListResponse},
        trade_statistics::DailyTradeStatsResponse,
    },
};

/// Returns the static security-listing query path with zero allocations.
const fn securities_path(non_delisted: bool, non_promoter: Option<bool>) -> &'static str {
    match (non_delisted, non_promoter) {
        (true, None) => "/api/nots/security?nonDelisted=true",
        (false, None) => "/api/nots/security?nonDelisted=false",
        (true, Some(true)) => "/api/nots/security?nonDelisted=true&nonPromoter=true",
        (true, Some(false)) => "/api/nots/security?nonDelisted=true&nonPromoter=false",
        (false, Some(true)) => "/api/nots/security?nonDelisted=false&nonPromoter=true",
        (false, Some(false)) => "/api/nots/security?nonDelisted=false&nonPromoter=false",
    }
}

/// Builds the security-detail endpoint path for `security_id`.
fn security_details_path(security_id: u64) -> String {
    format!("/api/nots/security/{security_id}")
}

/// Builds the daily trade-statistics endpoint path for an index or sub-index `index_id`.
fn daily_trade_statistics_path(index_id: u64) -> String {
    format!("/api/nots/securityDailyTradeStat/{index_id}")
}

impl Client {
    /// Lists securities filtered by `non_delisted` and optional `non_promoter` flags.
    ///
    /// Set `non_delisted` to `true` to exclude delisted listings, and optionally set
    /// `non_promoter` to filter promoter shares.
    pub async fn securities(
        &self,
        non_delisted: bool,
        non_promoter: Option<bool>,
    ) -> Result<SecurityListResponse, ClientError> {
        self.get(securities_path(non_delisted, non_promoter), Some("/"))
            .await
    }

    /// Returns descriptive and market data for one security.
    pub async fn security_details(&self, security_id: u64) -> Result<SecurityDetails, ClientError> {
        self.get(
            &security_details_path(security_id),
            Some(&format!("/marketdepth/{security_id}")),
        )
        .await
    }

    /// Returns daily trade statistics for securities belonging to the given index or sub-index `index_id` (from [`Client::nepse_index`] or [`Client::sector_index`]).
    pub async fn daily_trade_statistics(
        &self,
        index_id: u64,
    ) -> Result<DailyTradeStatsResponse, ClientError> {
        self.get(&daily_trade_statistics_path(index_id), Some("/"))
            .await
    }
}
