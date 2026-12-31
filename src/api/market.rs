//! Market status, indices, rankings, and summary endpoints.

use crate::{
    Client, ClientError,
    api::PathQueryBuilder,
    client::transport::PostVerificationMode,
    models::market::{
        IndexGraphResponse, IndexSnapshotResponse, MarketOpen, MarketSummaryHistoryResponse,
        MarketSummaryResponse, SectorIndexResponse, SectorSummaryResponse, TopGainersResponse,
        TopLosersResponse, TopTransactionResponse, TopTurnoverResponse, TopVolumeResponse,
    },
};

/// Builds the sectorwise summary path, optionally filtering by a `YYYY-MM-DD` business date.
fn sector_summary_path(business_date: Option<&str>) -> String {
    let mut qb = PathQueryBuilder::new("/api/nots/sectorwise", 28);
    qb.push_opt_encoded("businessDate", business_date);
    qb.finish()
}

/// Builds the index graph endpoint path for an index or sub-index `index_id`.
fn index_graph_path(index_id: u64) -> String {
    format!("/api/nots/graph/index/{index_id}")
}

impl Client {
    /// Returns the current market-open status.
    pub async fn market_open(&self) -> Result<MarketOpen, ClientError> {
        self.get("/api/nots/nepse-data/market-open", Some("/"))
            .await
    }

    /// Returns the latest NEPSE index snapshots.
    pub async fn nepse_index(&self) -> Result<IndexSnapshotResponse, ClientError> {
        self.get("/api/nots/nepse-index", Some("/")).await
    }

    /// Returns the current sector indices.
    pub async fn sector_index(&self) -> Result<SectorIndexResponse, ClientError> {
        self.get("/api/nots", Some("/")).await
    }

    /// Returns intraday graph data points for a main index or sub-index `index_id`
    /// (from [`Client::nepse_index`] or [`Client::sector_index`]).
    pub async fn index_graph(&self, index_id: u64) -> Result<IndexGraphResponse, ClientError> {
        self.post_verified(
            &index_graph_path(index_id),
            Some("/"),
            PostVerificationMode::Graph,
        )
        .await
    }

    /// Returns the top securities by traded value.
    ///
    /// Pass `include_all = true` to request the full ranking rather than the default top-ten slice.
    pub async fn top_turnover(
        &self,
        include_all: bool,
    ) -> Result<TopTurnoverResponse, ClientError> {
        let path = if include_all {
            "/api/nots/top-ten/turnover?all=true"
        } else {
            "/api/nots/top-ten/turnover?all=false"
        };
        self.get(path, Some("/")).await
    }

    /// Returns the top securities by traded volume.
    ///
    /// Pass `include_all = true` to request the full ranking rather than the default top-ten slice.
    pub async fn top_volume(&self, include_all: bool) -> Result<TopVolumeResponse, ClientError> {
        let path = if include_all {
            "/api/nots/top-ten/trade?all=true"
        } else {
            "/api/nots/top-ten/trade?all=false"
        };
        self.get(path, Some("/")).await
    }

    /// Returns the top securities by transaction count.
    ///
    /// Pass `include_all = true` to request the full ranking rather than the default top-ten slice.
    pub async fn top_transaction(
        &self,
        include_all: bool,
    ) -> Result<TopTransactionResponse, ClientError> {
        let path = if include_all {
            "/api/nots/top-ten/transaction?all=true"
        } else {
            "/api/nots/top-ten/transaction?all=false"
        };
        self.get(path, Some("/")).await
    }

    /// Returns the market's top price gainers.
    ///
    /// Pass `include_all = true` to request the full ranking rather than the default top-ten slice.
    pub async fn top_gainers(&self, include_all: bool) -> Result<TopGainersResponse, ClientError> {
        let path = if include_all {
            "/api/nots/top-ten/top-gainer?all=true"
        } else {
            "/api/nots/top-ten/top-gainer?all=false"
        };
        self.get(path, Some("/")).await
    }

    /// Returns the market's top price losers.
    ///
    /// Pass `include_all = true` to request the full ranking rather than the default top-ten slice.
    pub async fn top_losers(&self, include_all: bool) -> Result<TopLosersResponse, ClientError> {
        let path = if include_all {
            "/api/nots/top-ten/top-loser?all=true"
        } else {
            "/api/nots/top-ten/top-loser?all=false"
        };
        self.get(path, Some("/")).await
    }

    /// Returns the current market summary metrics.
    pub async fn market_summary(&self) -> Result<MarketSummaryResponse, ClientError> {
        self.get("/api/nots/market-summary/", Some("/")).await
    }

    /// Returns sector summaries, optionally filtered by a `YYYY-MM-DD` `business_date`.
    pub async fn sector_summary(
        &self,
        business_date: Option<&str>,
    ) -> Result<SectorSummaryResponse, ClientError> {
        let path = sector_summary_path(business_date);
        self.get(&path, Some("/sector-summary")).await
    }

    /// Returns historical market summaries.
    pub async fn market_summary_history(
        &self,
    ) -> Result<MarketSummaryHistoryResponse, ClientError> {
        self.get(
            "/api/nots/market-summary-history",
            Some("/market-summary-history"),
        )
        .await
    }
}
