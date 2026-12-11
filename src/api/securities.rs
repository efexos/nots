//! Security listings, individual security data, and trade statistics.

use crate::{
    Client, ClientError,
    models::{
        securities::{SecurityDetails, SecurityListResponse},
        trade_statistics::DailyTradeStatsResponse,
    },
};

/// Builds the security-listing query path with delisted and optional promoter filters.
fn securities_path(non_delisted: bool, non_promoter: Option<bool>) -> String {
    let mut path = format!(
        "/api/nots/security?nonDelisted={}",
        if non_delisted { "true" } else { "false" }
    );

    if let Some(non_promoter) = non_promoter {
        path.push_str("&nonPromoter=");
        path.push_str(if non_promoter { "true" } else { "false" });
    }

    path
}

/// Builds the security-detail endpoint path for `security_id`.
fn security_details_path(security_id: u64) -> String {
    format!("/api/nots/security/{security_id}")
}

/// Builds the daily trade-statistics endpoint path for `security_id`.
fn daily_trade_statistics_path(security_id: u64) -> String {
    format!("/api/nots/securityDailyTradeStat/{security_id}")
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
        self.get(&securities_path(non_delisted, non_promoter), Some("/"))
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

    /// Returns daily trade statistics for one security.
    pub async fn daily_trade_statistics(
        &self,
        security_id: u64,
    ) -> Result<DailyTradeStatsResponse, ClientError> {
        self.get(&daily_trade_statistics_path(security_id), Some("/"))
            .await
    }
}
