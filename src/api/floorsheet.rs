//! Floorsheet queries and local downloads.

use crate::{
    Client, ClientError,
    api::{
        build_query,
        download::{MAX_CONCURRENT_PAGE_REQUESTS, PageRequestPacer, retry_page_request},
    },
    client::transport::PostVerificationMode,
    models::{
        floorsheet::{FloorsheetOptions, FloorsheetResponse, FloorsheetSort},
        pagination::SortDirection,
    },
};
use std::path::Path;
use tokio::task::JoinSet;

/// Builds the floorsheet query path from optional filter, pagination, and sort parameters.
fn floorsheet_page_path(options: FloorsheetOptions) -> String {
    let page = options.page.map(|page| page.to_string());
    let size = options.size.map(|size| size.to_string());
    let stock_id = options.stock_id.map(|id| id.to_string());
    let buyer_broker = options.buyer_broker.map(|id| id.to_string());
    let seller_broker = options.seller_broker.map(|id| id.to_string());
    let sort = options.sort.unwrap_or(FloorsheetSort::ContractId);
    let direction = options.direction.unwrap_or(SortDirection::Desc);
    let sort = format!("{},{}", sort.as_query_value(), direction.as_query_value());

    let query = build_query(&[
        ("page", page.as_deref()),
        ("size", size.as_deref()),
        ("stockId", stock_id.as_deref()),
        ("buyerBroker", buyer_broker.as_deref()),
        ("sellerBroker", seller_broker.as_deref()),
        ("sort", Some(sort.as_str())),
    ]);

    format!("/api/nots/nepse-data/floorsheet?{query}")
}

impl Client {
    /// Fetches one page of floorsheet trades using the supplied filters and sorting.
    pub async fn floorsheet_page(
        &self,
        options: FloorsheetOptions,
    ) -> Result<FloorsheetResponse, ClientError> {
        self.post_verified(
            &floorsheet_page_path(options),
            Some("/floor-sheet"),
            PostVerificationMode::Standard,
        )
        .await
    }

    /// Downloads today's floorsheet pages concurrently and saves them under the response date.
    ///
    /// The first page reveals the total page count. Up to three page requests remain in flight,
    /// with their starts spaced by a short interval to avoid bursts. Transient transport errors
    /// and upstream throttling responses (including NEPSE's rate-limit `404`) receive up to six
    /// total attempts with exponential backoff and a shared cooldown across concurrent workers.
    /// All pages must succeed before the combined records are sorted, deduplicated, and written;
    /// an empty response produces no file because it contains no business date.
    pub async fn download_today_floorsheet(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let pacer = PageRequestPacer::new();
        let first_page = retry_page_request("floorsheet", 1, pacer.clone(), || {
            let client = self.clone();
            async move {
                client
                    .floorsheet_page(FloorsheetOptions {
                        size: Some(500),
                        sort: Some(FloorsheetSort::ContractId),
                        direction: Some(SortDirection::Asc),
                        ..FloorsheetOptions::default()
                    })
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
            while next_page < total_pages && pending.len() < MAX_CONCURRENT_PAGE_REQUESTS {
                let page = next_page;
                let client = self.clone();
                let pacer = pacer.clone();
                pending.spawn(async move {
                    let response = retry_page_request("floorsheet", page + 1, pacer, || {
                        let client = client.clone();
                        async move {
                            client
                                .floorsheet_page(FloorsheetOptions {
                                    page: Some(page),
                                    size: Some(500),
                                    sort: Some(FloorsheetSort::ContractId),
                                    direction: Some(SortDirection::Asc),
                                    ..FloorsheetOptions::default()
                                })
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

        floorsheets.sort_by(|left, right| {
            left.trade_time
                .cmp(&right.trade_time)
                .then_with(|| left.contract_id.cmp(&right.contract_id))
        });
        floorsheets.dedup_by_key(|trade| trade.contract_id);

        let directory = directory.as_ref();
        tokio::fs::create_dir_all(directory).await?;
        let file_path = directory.join(format!("{business_date}.json"));
        let content = serde_json::to_vec_pretty(&floorsheets)?;
        tokio::fs::write(file_path, content).await?;

        Ok(())
    }
}
