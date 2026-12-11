//! Daily-price queries and local downloads.

use crate::{
    Client, ClientError,
    api::{
        build_query,
        download::{MAX_CONCURRENT_PAGE_REQUESTS, PageRequestPacer, retry_page_request},
    },
    models::{pagination::PageResponse, prices::DailyPrice},
};
use jiff::ToSpan;
use std::{path::Path, time::Duration};
use tokio::task::JoinSet;

/// Builds the paginated daily-price query path from optional filter parameters.
fn daily_prices_page_path(
    page: Option<u32>,
    size: Option<u32>,
    security_id: Option<u64>,
    business_date: Option<&str>,
) -> String {
    let page = page.map(|page| page.to_string());
    let size = size.map(|size| size.to_string());
    let security_id = security_id.map(|id| id.to_string());

    let query = build_query(&[
        ("page", page.as_deref()),
        ("size", size.as_deref()),
        ("securityId", security_id.as_deref()),
        ("businessDate", business_date),
    ]);

    if query.is_empty() {
        "/api/nots/nepse-data/today-price".to_owned()
    } else {
        format!("/api/nots/nepse-data/today-price?{query}")
    }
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
        let verification_code = self.post_verification_code().await;
        let response: serde_json::Value = self
            .post(
                &daily_prices_page_path(page, size, security_id, business_date),
                &serde_json::json!({
                    "id": verification_code
                }),
                Some("/today-price"),
            )
            .await?;

        match response {
            serde_json::Value::Array(items) if items.is_empty() => Ok(PageResponse::default()),
            response => Ok(serde_json::from_value(response)?),
        }
    }

    /// Downloads all prices for the current business date into a date-named JSON file.
    ///
    /// The file uses the date in the first returned record. If the service returns no prices,
    /// the empty result is saved using the local current date.
    pub async fn download_today_prices(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let prices = self.fetch_all_prices_for_date(None).await?;

        let date = prices
            .first()
            .map(|price| price.business_date.clone())
            .unwrap_or_else(|| jiff::ZonedDateTime::now().date().to_string());
        let directory = directory.as_ref();
        tokio::fs::create_dir_all(directory).await?;
        let file_path = directory.join(format!("{date}.json"));
        let content = serde_json::to_vec_pretty(&prices)?;
        tokio::fs::write(file_path, content).await?;

        Ok(())
    }

    /// Downloads all prices for a specific `YYYY-MM-DD` business date into a date-named JSON file.
    ///
    /// Uses the business date from the first returned record, or falls back to the local
    /// current date when the response is empty.
    pub async fn download_today_prices_date(
        &self,
        date: &str,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let prices = self.fetch_all_prices_for_date(Some(date)).await?;

        let date = prices
            .first()
            .map(|price| price.business_date.clone())
            .unwrap_or_else(|| jiff::ZonedDateTime::now().date().to_string());
        let directory = directory.as_ref();
        tokio::fs::create_dir_all(directory).await?;
        let file_path = directory.join(format!("{date}.json"));
        let content = serde_json::to_vec_pretty(&prices)?;
        tokio::fs::write(file_path, content).await?;

        Ok(())
    }

    /// Downloads recent daily prices into date-named JSON files.
    ///
    /// The method starts with the latest available business date and walks backward until
    /// it encounters twenty consecutive dates with no data. A short delay is retained
    /// between business-date requests to avoid an aggressive request burst.
    pub async fn download_price_history(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        const EMPTY_DATES_TO_STOP: u8 = 20;

        let directory = directory.as_ref();
        tokio::fs::create_dir_all(directory).await?;

        let latest_prices = self.fetch_all_prices_for_date(None).await?;
        let mut date = if let Some(latest_business_date) =
            latest_prices.first().map(|price| &price.business_date)
        {
            let file_path = directory.join(format!("{latest_business_date}.json"));
            let content = serde_json::to_vec_pretty(&latest_prices)?;
            tokio::fs::write(file_path, content).await?;
            tracing::info!(
                date = %latest_business_date,
                price_count = latest_prices.len(),
                "saved daily prices"
            );
            latest_business_date
                .parse::<jiff::civil::Date>()?
                .checked_sub(1.day())?
        } else {
            return Ok(());
        };
        let mut consecutive_empty_dates = 0;

        while consecutive_empty_dates < EMPTY_DATES_TO_STOP {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let date_string = date.to_string();
            let prices = self.fetch_all_prices_for_date(Some(&date_string)).await?;

            if prices.is_empty() {
                consecutive_empty_dates += 1;
                tracing::info!(
                    date = %date_string,
                    consecutive_empty_dates,
                    limit = EMPTY_DATES_TO_STOP,
                    "no daily prices found"
                );
            } else {
                consecutive_empty_dates = 0;
                let file_path = directory.join(format!("{date_string}.json"));
                let content = serde_json::to_vec_pretty(&prices)?;
                tokio::fs::write(file_path, content).await?;
                tracing::info!(
                    date = %date_string,
                    price_count = prices.len(),
                    "saved daily prices"
                );
            }

            date = date.checked_sub(1.day())?;
        }

        Ok(())
    }

    /// Fetches all pages for one business date, preserving page order.
    ///
    /// The first page reveals the total page count. Remaining pages are fetched concurrently,
    /// with no more than [`MAX_CONCURRENT_PAGE_REQUESTS`] requests in flight at a time.
    async fn fetch_all_prices_for_date(
        &self,
        business_date: Option<&str>,
    ) -> Result<Vec<DailyPrice>, ClientError> {
        let first_page = self
            .daily_prices_page(None, Some(500), None, business_date)
            .await?;

        let total_pages = first_page.total_pages;
        let mut prices = first_page.content;
        let mut next_page = 1;
        let mut pending = JoinSet::new();
        let pacer = PageRequestPacer::new();
        let mut page_results = Vec::with_capacity(total_pages.saturating_sub(1) as usize);

        tracing::debug!(
            page = 1,
            total_pages = total_pages.max(1),
            "downloaded price page"
        );

        while next_page < total_pages || !pending.is_empty() {
            while next_page < total_pages && pending.len() < MAX_CONCURRENT_PAGE_REQUESTS {
                let page = next_page;
                let client = self.clone();
                let business_date = business_date.map(str::to_owned);
                let pacer = pacer.clone();
                pending.spawn(async move {
                    let response = retry_page_request("daily prices", page + 1, pacer, || {
                        let client = client.clone();
                        let business_date = business_date.clone();
                        async move {
                            client
                                .daily_prices_page(
                                    Some(page),
                                    Some(500),
                                    None,
                                    business_date.as_deref(),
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
