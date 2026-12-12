//! Margin trading report queries and local downloads.

use crate::{
    Client, ClientError,
    api::{
        build_query,
        download::{MAX_CONCURRENT_PAGE_REQUESTS, PageRequestPacer, retry_page_request},
    },
    models::margin::{MarginTradeReport, MarginTradesReportResponse},
};
use jiff::ToSpan;
use std::{path::Path, time::Duration};
use tokio::task::JoinSet;

/// Builds the margin trades report path from optional pagination and `YYYY-MM-DD` date filters.
fn margin_trades_report_path(
    page: Option<u32>,
    size: Option<u32>,
    business_date: Option<&str>,
) -> String {
    let page = page.map(|page| page.to_string());
    let size = size.map(|size| size.to_string());
    let query = build_query(&[
        ("page", page.as_deref()),
        ("size", size.as_deref()),
        ("businessDate", business_date),
    ]);

    if query.is_empty() {
        "/api/margin/trades-report".to_owned()
    } else {
        format!("/api/margin/trades-report?{query}")
    }
}

impl Client {
    /// Returns one page of the margin trades report, optionally filtered by a `YYYY-MM-DD` `business_date`.
    ///
    /// `page` is zero-based when supplied.
    pub async fn margin_trades_report(
        &self,
        page: Option<u32>,
        size: Option<u32>,
        business_date: Option<&str>,
    ) -> Result<MarginTradesReportResponse, ClientError> {
        let response: serde_json::Value = self
            .get(
                &margin_trades_report_path(page, size, business_date),
                Some("/margin-trades"),
            )
            .await?;

        match response {
            serde_json::Value::Array(items) if items.is_empty() => {
                Ok(MarginTradesReportResponse::default())
            }
            response => Ok(serde_json::from_value(response)?),
        }
    }

    /// Downloads all margin trade report rows for the current business date into a date-named JSON file.
    ///
    /// The file uses the date in the first returned record. If the service returns no records,
    /// the empty result is saved using the local current date.
    pub async fn download_today_margin_trades(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let trades = self.fetch_all_margin_trades_for_date(None).await?;

        let date = trades
            .first()
            .map(|trade| trade.business_date.clone())
            .unwrap_or_else(|| jiff::ZonedDateTime::now().date().to_string());
        let directory = directory.as_ref();
        tokio::fs::create_dir_all(directory).await?;
        let file_path = directory.join(format!("{date}.json"));
        let content = serde_json::to_vec_pretty(&trades)?;
        tokio::fs::write(file_path, content).await?;

        Ok(())
    }

    /// Downloads all margin trade report rows for a specific `YYYY-MM-DD` business date into a date-named JSON file.
    ///
    /// Uses the business date from the first returned record, or falls back to the requested
    /// `date` when the response is empty.
    pub async fn download_margin_trades_date(
        &self,
        date: &str,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let trades = self.fetch_all_margin_trades_for_date(Some(date)).await?;

        let date = trades
            .first()
            .map(|trade| trade.business_date.as_str())
            .unwrap_or(date);
        let directory = directory.as_ref();
        tokio::fs::create_dir_all(directory).await?;
        let file_path = directory.join(format!("{date}.json"));
        let content = serde_json::to_vec_pretty(&trades)?;
        tokio::fs::write(file_path, content).await?;

        Ok(())
    }

    /// Downloads recent margin trade reports into date-named JSON files.
    ///
    /// The method starts with the latest available business date and walks backward until
    /// it encounters twenty consecutive dates with no data. A short delay is retained
    /// between business-date requests to avoid an aggressive request burst.
    pub async fn download_margin_trades_history(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        const EMPTY_DATES_TO_STOP: u8 = 20;

        let directory = directory.as_ref();
        tokio::fs::create_dir_all(directory).await?;

        let latest_trades = self.fetch_all_margin_trades_for_date(None).await?;
        let mut date = if let Some(latest_business_date) =
            latest_trades.first().map(|trade| &trade.business_date)
        {
            let file_path = directory.join(format!("{latest_business_date}.json"));
            let content = serde_json::to_vec_pretty(&latest_trades)?;
            tokio::fs::write(file_path, content).await?;
            tracing::info!(
                date = %latest_business_date,
                trade_count = latest_trades.len(),
                "saved margin trades"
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
            let trades = self
                .fetch_all_margin_trades_for_date(Some(&date_string))
                .await?;

            if trades.is_empty() {
                consecutive_empty_dates += 1;
                tracing::info!(
                    date = %date_string,
                    consecutive_empty_dates,
                    limit = EMPTY_DATES_TO_STOP,
                    "no margin trades found"
                );
            } else {
                consecutive_empty_dates = 0;
                let file_path = directory.join(format!("{date_string}.json"));
                let content = serde_json::to_vec_pretty(&trades)?;
                tokio::fs::write(file_path, content).await?;
                tracing::info!(
                    date = %date_string,
                    trade_count = trades.len(),
                    "saved margin trades"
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
    async fn fetch_all_margin_trades_for_date(
        &self,
        business_date: Option<&str>,
    ) -> Result<Vec<MarginTradeReport>, ClientError> {
        let first_page = self
            .margin_trades_report(None, Some(500), business_date)
            .await?;

        let total_pages = first_page.page.total_pages;
        let mut trades = first_page.page.content;
        let mut next_page = 1;
        let mut pending = JoinSet::new();
        let pacer = PageRequestPacer::new();
        let mut page_results = Vec::with_capacity(total_pages.saturating_sub(1) as usize);

        tracing::debug!(
            page = 1,
            total_pages = total_pages.max(1),
            "downloaded margin trades page"
        );

        while next_page < total_pages || !pending.is_empty() {
            while next_page < total_pages && pending.len() < MAX_CONCURRENT_PAGE_REQUESTS {
                let page = next_page;
                let client = self.clone();
                let business_date = business_date.map(str::to_owned);
                let pacer = pacer.clone();
                pending.spawn(async move {
                    let response = retry_page_request("margin trades", page + 1, pacer, || {
                        let client = client.clone();
                        let business_date = business_date.clone();
                        async move {
                            client
                                .margin_trades_report(
                                    Some(page),
                                    Some(500),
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
            page_results.push((page, response.page.content));
            tracing::debug!(
                page = page + 1,
                total_pages,
                "downloaded margin trades page"
            );
        }

        page_results.sort_unstable_by_key(|(page, _)| *page);
        for (_, page_trades) in page_results {
            trades.extend(page_trades);
        }

        Ok(trades)
    }
}

#[cfg(test)]
mod tests {
    use super::margin_trades_report_path;

    #[test]
    fn margin_trades_report_path_formats_optional_filters() {
        assert_eq!(
            margin_trades_report_path(None, None, None),
            "/api/margin/trades-report"
        );
        assert_eq!(
            margin_trades_report_path(Some(1), Some(20), None),
            "/api/margin/trades-report?page=1&size=20"
        );
        assert_eq!(
            margin_trades_report_path(None, Some(20), Some("2026-12-08")),
            "/api/margin/trades-report?size=20&businessDate=2026-12-08"
        );
        assert_eq!(
            margin_trades_report_path(Some(0), Some(500), Some("2026-12-08")),
            "/api/margin/trades-report?page=0&size=500&businessDate=2026-12-08"
        );
    }
}
