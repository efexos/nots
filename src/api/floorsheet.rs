//! Floorsheet queries and local atomic JSON downloads.

use std::path::Path;
use std::time::Duration;

use tokio::task::JoinSet;

use crate::{
    Client, ClientError,
    api::{
        PathQueryBuilder,
        download::{PageRequestPacer, retry_page_request, write_json_entry},
    },
    client::transport::PostVerificationMode,
    models::{
        floorsheet::{FloorsheetOptions, FloorsheetResponse, FloorsheetSort},
        pagination::SortDirection,
    },
};

/// Estimated pretty-printed JSON size per floorsheet trade record (bytes).
const ESTIMATED_BYTES_PER_TRADE: usize = 384;

/// Builds the floorsheet query path from optional filter, pagination, and sort parameters.
fn floorsheet_page_path(options: FloorsheetOptions) -> String {
    let sort = options.sort.unwrap_or(FloorsheetSort::ContractId);
    let direction = options.direction.unwrap_or(SortDirection::Desc);

    let mut qb = PathQueryBuilder::new("/api/nots/nepse-data/floorsheet", 96);
    qb.push_opt_display("page", options.page);
    qb.push_opt_display("size", options.size);
    qb.push_opt_display("stockId", options.stock_id);
    qb.push_opt_display("buyerBroker", options.buyer_broker);
    qb.push_opt_display("sellerBroker", options.seller_broker);
    qb.push_display(
        "sort",
        format_args!("{},{}", sort.as_query_value(), direction.as_query_value()),
    );
    qb.finish()
}

impl Client {
    /// Fetches one page of floorsheet trades using the supplied filters and sorting.
    pub async fn floorsheet_page(
        &self,
        options: FloorsheetOptions,
    ) -> Result<FloorsheetResponse, ClientError> {
        self.floorsheet_page_with_timeout(options, None).await
    }

    async fn floorsheet_page_with_timeout(
        &self,
        options: FloorsheetOptions,
        timeout: Option<Duration>,
    ) -> Result<FloorsheetResponse, ClientError> {
        let path = floorsheet_page_path(options);
        self.post_verified_with_timeout(
            &path,
            Some("/floor-sheet"),
            PostVerificationMode::Standard,
            timeout,
        )
        .await
    }

    /// Downloads today's floorsheet pages concurrently and atomically saves `<business_date>.json`.
    ///
    /// The first page reveals the total page count. Remaining pages are fetched concurrently
    /// within the client's configured concurrency and start-pacing bounds, with exponential
    /// backoff and shared cooldown on transient failures and upstream throttling. Records are
    /// sorted in-place (`sort_unstable_by`), deduplicated by `contract_id`, and written
    /// atomically on Tokio's blocking pool; an empty response produces no file because no
    /// business date is available.
    pub async fn download_today_floorsheet(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let cfg = self.pagination_config();
        let pacer = PageRequestPacer::new(cfg.request_interval);

        let first_page =
            retry_page_request("floorsheet", 1, pacer.clone(), cfg.page_timeout, || {
                let client = self.clone();
                let timeout = cfg.page_timeout;
                async move {
                    client
                        .floorsheet_page_with_timeout(
                            FloorsheetOptions {
                                size: Some(500),
                                sort: Some(FloorsheetSort::ContractId),
                                direction: Some(SortDirection::Asc),
                                ..FloorsheetOptions::default()
                            },
                            Some(timeout),
                        )
                        .await
                }
            })
            .await?;

        let total_pages = first_page.floorsheets.total_pages;
        let mut floorsheets = Vec::with_capacity(
            usize::try_from(first_page.floorsheets.total_elements)
                .unwrap_or(first_page.floorsheets.content.len()),
        );
        floorsheets.extend(first_page.floorsheets.content);
        let mut next_page = 1;
        let mut pending = JoinSet::new();

        tracing::debug!(
            page = 1,
            total_pages = total_pages.max(1),
            "downloaded floorsheet page"
        );

        while next_page < total_pages || !pending.is_empty() {
            while next_page < total_pages && pending.len() < cfg.max_concurrent_pages {
                let page = next_page;
                let client = self.clone();
                let pacer = pacer.clone();
                let timeout = cfg.page_timeout;
                pending.spawn(async move {
                    let response =
                        retry_page_request("floorsheet", page + 1, pacer, timeout, || {
                            let client = client.clone();
                            async move {
                                client
                                    .floorsheet_page_with_timeout(
                                        FloorsheetOptions {
                                            page: Some(page),
                                            size: Some(500),
                                            sort: Some(FloorsheetSort::ContractId),
                                            direction: Some(SortDirection::Asc),
                                            ..FloorsheetOptions::default()
                                        },
                                        Some(timeout),
                                    )
                                    .await
                            }
                        })
                        .await;
                    (page, response)
                });
                next_page += 1;
            }

            let Some(result) = pending.join_next().await else {
                break;
            };
            let (page, response) = result?;
            let response = response?;
            floorsheets.extend(response.floorsheets.content);
            tracing::debug!(page = page + 1, total_pages, "downloaded floorsheet page");
        }

        let Some(business_date) = floorsheets
            .first()
            .map(|floorsheet| floorsheet.business_date.clone())
        else {
            tracing::debug!("No floorsheet records returned; skipping file write.");
            return Ok(());
        };

        // Total ordering by `(trade_time, contract_id)` with zero auxiliary heap allocation.
        floorsheets.sort_unstable_by(|left, right| {
            left.trade_time
                .cmp(&right.trade_time)
                .then_with(|| left.contract_id.cmp(&right.contract_id))
        });
        floorsheets.dedup_by_key(|trade| trade.contract_id);

        let estimated = floorsheets
            .len()
            .saturating_mul(ESTIMATED_BYTES_PER_TRADE);
        write_json_entry(directory.as_ref(), business_date, floorsheets, estimated).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floorsheet_page_path_formats_filters_and_defaults() {
        assert_eq!(
            floorsheet_page_path(FloorsheetOptions::default()),
            "/api/nots/nepse-data/floorsheet?sort=contractId,desc"
        );
        assert_eq!(
            floorsheet_page_path(FloorsheetOptions {
                page: Some(2),
                size: Some(500),
                stock_id: Some(131),
                buyer_broker: Some(10),
                seller_broker: Some(20),
                sort: Some(FloorsheetSort::Amount),
                direction: Some(SortDirection::Asc),
            }),
            "/api/nots/nepse-data/floorsheet?page=2&size=500&stockId=131&buyerBroker=10&sellerBroker=20&sort=amount,asc"
        );
    }
}
