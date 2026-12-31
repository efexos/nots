//! Daily-price queries and local atomic JSON downloads.

use std::path::Path;
use std::time::Duration;

use tokio::task::JoinSet;

use crate::{
    Client, ClientError,
    api::{
        PathQueryBuilder,
        download::{
            CONSECUTIVE_ERRORS_TO_STOP, EMPTY_DATES_TO_STOP, HistoryStopReason, HistoryWalkTracker,
            PageRequestPacer, is_upstream_request_error, retry_page_request, write_json_entry,
        },
    },
    client::{date::CivilDate, transport::PostVerificationMode},
    models::{pagination::PageResponse, prices::DailyPrice},
};

/// Estimated pretty-printed JSON size per daily-price record (bytes).
const ESTIMATED_BYTES_PER_PRICE: usize = 420;

/// Builds the paginated daily-price query path from optional filter parameters.
fn daily_prices_page_path(
    page: Option<u32>,
    size: Option<u32>,
    security_id: Option<u64>,
    business_date: Option<&str>,
) -> String {
    let mut qb = PathQueryBuilder::new("/api/nots/nepse-data/today-price", 64);
    qb.push_opt_display("page", page);
    qb.push_opt_display("size", size);
    qb.push_opt_display("securityId", security_id);
    qb.push_opt_encoded("businessDate", business_date);
    qb.finish()
}

impl Client {
    /// Fetches one page of daily prices, optionally filtered by security and `YYYY-MM-DD` date.
    ///
    /// `page` is zero-based when supplied.
    pub async fn daily_prices_page(
        &self,
        page: Option<u32>,
        size: Option<u32>,
        security_id: Option<u64>,
        business_date: Option<&str>,
    ) -> Result<PageResponse<DailyPrice>, ClientError> {
        self.daily_prices_page_with_timeout(page, size, security_id, business_date, None)
            .await
    }

    async fn daily_prices_page_with_timeout(
        &self,
        page: Option<u32>,
        size: Option<u32>,
        security_id: Option<u64>,
        business_date: Option<&str>,
        timeout: Option<Duration>,
    ) -> Result<PageResponse<DailyPrice>, ClientError> {
        let path = daily_prices_page_path(page, size, security_id, business_date);
        self.post_verified_or_empty_array(
            &path,
            Some("/today-price"),
            PostVerificationMode::Standard,
            timeout,
        )
        .await
    }

    /// Downloads all prices for the current business date into an atomic `<business_date>.json` file.
    ///
    /// The file uses the date in the first returned record. If the service returns no prices,
    /// the empty result is saved using the local current date.
    pub async fn download_today_prices(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let pacer = PageRequestPacer::new(self.pagination_config().request_interval);
        let prices = self.fetch_all_prices_for_date(None, &pacer).await?;

        let date = prices
            .first()
            .map(|price| price.business_date.clone())
            .unwrap_or_else(|| CivilDate::today_local().to_string());
        let estimated = prices.len().saturating_mul(ESTIMATED_BYTES_PER_PRICE);
        write_json_entry(directory.as_ref(), date, prices, estimated).await
    }

    /// Downloads all prices for a specific `YYYY-MM-DD` business date into an atomic `<business_date>.json` file.
    ///
    /// Uses the business date from the first returned record, or falls back to the requested
    /// `date` when the response is empty.
    pub async fn download_today_prices_date(
        &self,
        date: &str,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let pacer = PageRequestPacer::new(self.pagination_config().request_interval);
        let prices = self.fetch_all_prices_for_date(Some(date), &pacer).await?;

        let resolved_date = prices
            .first()
            .map(|price| price.business_date.clone())
            .unwrap_or_else(|| date.to_owned());
        let estimated = prices.len().saturating_mul(ESTIMATED_BYTES_PER_PRICE);
        write_json_entry(directory.as_ref(), resolved_date, prices, estimated).await
    }

    /// Downloads available daily price history into atomic date-named JSON files.
    ///
    /// Starts with the latest available business date and walks backward, sharing one request
    /// pacer across all dates. Stops cleanly and logs the earliest available date once either
    /// twenty consecutive dates return no data or three consecutive subsequent date requests
    /// fail with upstream errors (such as NEPSE's one-year `"Searched Date is not valid."`
    /// cutoff). Local I/O, persistence, and authentication failures still propagate as errors.
    pub async fn download_price_history(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let directory = directory.as_ref();
        let pacer = PageRequestPacer::new(self.pagination_config().request_interval);

        let latest_prices = self.fetch_all_prices_for_date(None, &pacer).await?;
        let Some(latest_business_date) =
            latest_prices.first().map(|price| price.business_date.clone())
        else {
            tracing::info!("no daily prices returned for latest business date");
            return Ok(());
        };

        let price_count = latest_prices.len();
        let estimated = price_count.saturating_mul(ESTIMATED_BYTES_PER_PRICE);
        let mut date = CivilDate::parse(&latest_business_date)?.prev_day()?;
        write_json_entry(
            directory,
            latest_business_date.clone(),
            latest_prices,
            estimated,
        )
        .await?;
        tracing::info!(
            date = %latest_business_date,
            price_count,
            "saved daily prices"
        );

        let mut tracker = HistoryWalkTracker::new(latest_business_date);

        loop {
            let date_string = date.to_string();
            match self
                .fetch_all_prices_for_date(Some(&date_string), &pacer)
                .await
            {
                Ok(prices) if prices.is_empty() => {
                    let stop = tracker.record_empty();
                    tracing::info!(
                        date = %date_string,
                        consecutive_empty_dates = tracker.consecutive_no_data(),
                        limit = EMPTY_DATES_TO_STOP,
                        "no daily prices found"
                    );
                    if stop.is_some() {
                        tracing::info!(
                            earliest_date = %tracker.earliest_saved_date(),
                            latest_date = %tracker.latest_saved_date(),
                            saved_dates = tracker.saved_dates(),
                            "daily price history download complete; data is available up to earliest_date only"
                        );
                        break;
                    }
                }
                Ok(prices) => {
                    let price_count = prices.len();
                    let estimated = price_count.saturating_mul(ESTIMATED_BYTES_PER_PRICE);
                    write_json_entry(directory, date_string.clone(), prices, estimated).await?;
                    tracker.record_saved(date_string.clone());
                    tracing::info!(
                        date = %date_string,
                        price_count,
                        "saved daily prices"
                    );
                }
                Err(error) if is_upstream_request_error(&error) => {
                    let stop = tracker.record_request_error(&error);
                    tracing::warn!(
                        date = %date_string,
                        consecutive_request_errors = tracker.consecutive_request_errors(),
                        limit = CONSECUTIVE_ERRORS_TO_STOP,
                        error = %error,
                        "daily prices request failed for historical date"
                    );
                    if let Some(reason) = stop {
                        let detail = match reason {
                            HistoryStopReason::ConsecutiveRequestErrors => {
                                "daily price history stopped after consecutive request errors; data is available up to earliest_date only"
                            }
                            HistoryStopReason::ConsecutiveNoData => {
                                "daily price history stopped after consecutive unavailable dates; data is available up to earliest_date only"
                            }
                        };
                        tracing::warn!(
                            earliest_date = %tracker.earliest_saved_date(),
                            latest_date = %tracker.latest_saved_date(),
                            saved_dates = tracker.saved_dates(),
                            stop_date = %date_string,
                            last_error = tracker.last_error().unwrap_or(""),
                            "{detail}"
                        );
                        break;
                    }
                }
                Err(error) => return Err(error),
            }

            date = date.prev_day()?;
        }

        Ok(())
    }

    /// Fetches all pages for one business date, preserving page order, with retries and pacing
    /// applied to every page including the first.
    async fn fetch_all_prices_for_date(
        &self,
        business_date: Option<&str>,
        pacer: &PageRequestPacer,
    ) -> Result<Vec<DailyPrice>, ClientError> {
        let cfg = self.pagination_config();
        let owned_date = business_date.map(str::to_owned);

        let first_page =
            retry_page_request("daily prices", 1, pacer.clone(), cfg.page_timeout, || {
                let client = self.clone();
                let business_date = owned_date.clone();
                let timeout = cfg.page_timeout;
                async move {
                    client
                        .daily_prices_page_with_timeout(
                            None,
                            Some(500),
                            None,
                            business_date.as_deref(),
                            Some(timeout),
                        )
                        .await
                }
            })
            .await?;

        let total_pages = first_page.total_pages;
        let mut prices = Vec::with_capacity(
            usize::try_from(first_page.total_elements).unwrap_or(first_page.content.len()),
        );
        prices.extend(first_page.content);

        tracing::debug!(
            page = 1,
            total_pages = total_pages.max(1),
            "downloaded price page"
        );

        if total_pages <= 1 {
            return Ok(prices);
        }

        let mut next_page = 1;
        let mut pending = JoinSet::new();
        let mut page_results = Vec::with_capacity((total_pages - 1) as usize);

        while next_page < total_pages || !pending.is_empty() {
            while next_page < total_pages && pending.len() < cfg.max_concurrent_pages {
                let page = next_page;
                let client = self.clone();
                let business_date = owned_date.clone();
                let pacer = pacer.clone();
                let timeout = cfg.page_timeout;
                pending.spawn(async move {
                    let response =
                        retry_page_request("daily prices", page + 1, pacer, timeout, || {
                            let client = client.clone();
                            let business_date = business_date.clone();
                            async move {
                                client
                                    .daily_prices_page_with_timeout(
                                        Some(page),
                                        Some(500),
                                        None,
                                        business_date.as_deref(),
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
            page_results.push((page, response.content));
            tracing::debug!(page = page + 1, total_pages, "downloaded price page");
        }

        page_results.sort_unstable_by_key(|(page, _)| *page);
        for (_, page_prices) in page_results {
            prices.extend(page_prices);
        }

        Ok(prices)
    }
}
