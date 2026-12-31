//! Margin trading report queries and local atomic JSON downloads.

use std::path::Path;
use std::time::Duration;

use tokio::task::JoinSet;

use crate::{
    Client, ClientError,
    api::{
        PathQueryBuilder,
        download::{PageRequestPacer, retry_page_request, write_json_entry},
    },
    client::date::CivilDate,
    models::margin::{MarginTradeReport, MarginTradesReportResponse},
};

/// Estimated pretty-printed JSON size per margin trade record (bytes).
const ESTIMATED_BYTES_PER_MARGIN_TRADE: usize = 256;

/// Builds the margin trades report path from optional pagination and `YYYY-MM-DD` date filters.
fn margin_trades_report_path(
    page: Option<u32>,
    size: Option<u32>,
    business_date: Option<&str>,
) -> String {
    let mut qb = PathQueryBuilder::new("/api/margin/trades-report", 48);
    qb.push_opt_display("page", page);
    qb.push_opt_display("size", size);
    qb.push_opt_encoded("businessDate", business_date);
    qb.finish()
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
        self.margin_trades_report_with_timeout(page, size, business_date, None)
            .await
    }

    async fn margin_trades_report_with_timeout(
        &self,
        page: Option<u32>,
        size: Option<u32>,
        business_date: Option<&str>,
        timeout: Option<Duration>,
    ) -> Result<MarginTradesReportResponse, ClientError> {
        let path = margin_trades_report_path(page, size, business_date);
        self.get_or_empty_array(&path, Some("/margin-trades"), timeout)
            .await
    }

    /// Downloads all margin trade report rows for the current business date into an atomic `<business_date>.json` file.
    ///
    /// The file uses the date in the first returned record. If the service returns no records,
    /// the empty result is saved using the local current date.
    pub async fn download_today_margin_trades(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let pacer = PageRequestPacer::new(self.pagination_config().request_interval);
        let trades = self.fetch_all_margin_trades_for_date(None, &pacer).await?;

        let date = trades
            .first()
            .map(|trade| trade.business_date.clone())
            .unwrap_or_else(|| CivilDate::today_local().to_string());
        let estimated = trades
            .len()
            .saturating_mul(ESTIMATED_BYTES_PER_MARGIN_TRADE);
        write_json_entry(directory.as_ref(), date, trades, estimated).await
    }

    /// Downloads all margin trade report rows for a specific `YYYY-MM-DD` business date into an atomic `<business_date>.json` file.
    ///
    /// Uses the business date from the first returned record, or falls back to the requested
    /// `date` when the response is empty.
    pub async fn download_margin_trades_date(
        &self,
        date: &str,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let pacer = PageRequestPacer::new(self.pagination_config().request_interval);
        let trades = self
            .fetch_all_margin_trades_for_date(Some(date), &pacer)
            .await?;

        let resolved_date = trades
            .first()
            .map(|trade| trade.business_date.clone())
            .unwrap_or_else(|| date.to_owned());
        let estimated = trades
            .len()
            .saturating_mul(ESTIMATED_BYTES_PER_MARGIN_TRADE);
        write_json_entry(directory.as_ref(), resolved_date, trades, estimated).await
    }

    /// Downloads recent margin trade reports into atomic date-named JSON files.
    ///
    /// Starts with the latest available business date and walks backward until twenty
    /// consecutive dates return no data, sharing one request pacer across all dates.
    pub async fn download_margin_trades_history(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        const EMPTY_DATES_TO_STOP: u8 = 20;

        let directory = directory.as_ref();
        let pacer = PageRequestPacer::new(self.pagination_config().request_interval);

        let latest_trades = self.fetch_all_margin_trades_for_date(None, &pacer).await?;
        let mut date = if let Some(latest_business_date) =
            latest_trades.first().map(|trade| trade.business_date.clone())
        {
            let trade_count = latest_trades.len();
            let estimated = trade_count.saturating_mul(ESTIMATED_BYTES_PER_MARGIN_TRADE);
            let next_date = CivilDate::parse(&latest_business_date)?.prev_day()?;
            write_json_entry(
                directory,
                latest_business_date.clone(),
                latest_trades,
                estimated,
            )
            .await?;
            tracing::info!(
                date = %latest_business_date,
                trade_count,
                "saved margin trades"
            );
            next_date
        } else {
            return Ok(());
        };
        let mut consecutive_empty_dates = 0;

        while consecutive_empty_dates < EMPTY_DATES_TO_STOP {
            let date_string = date.to_string();
            let trades = self
                .fetch_all_margin_trades_for_date(Some(&date_string), &pacer)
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
                let trade_count = trades.len();
                let estimated = trade_count.saturating_mul(ESTIMATED_BYTES_PER_MARGIN_TRADE);
                write_json_entry(directory, date_string.clone(), trades, estimated).await?;
                tracing::info!(
                    date = %date_string,
                    trade_count,
                    "saved margin trades"
                );
            }

            date = date.prev_day()?;
        }

        Ok(())
    }

    /// Fetches all pages for one business date, preserving page order, with retries and pacing
    /// applied to every page including the first.
    async fn fetch_all_margin_trades_for_date(
        &self,
        business_date: Option<&str>,
        pacer: &PageRequestPacer,
    ) -> Result<Vec<MarginTradeReport>, ClientError> {
        let cfg = self.pagination_config();
        let owned_date = business_date.map(str::to_owned);

        let first_page =
            retry_page_request("margin trades", 1, pacer.clone(), cfg.page_timeout, || {
                let client = self.clone();
                let business_date = owned_date.clone();
                let timeout = cfg.page_timeout;
                async move {
                    client
                        .margin_trades_report_with_timeout(
                            None,
                            Some(500),
                            business_date.as_deref(),
                            Some(timeout),
                        )
                        .await
                }
            })
            .await?;

        let total_pages = first_page.page.total_pages;
        let mut trades = Vec::with_capacity(
            usize::try_from(first_page.page.total_elements)
                .unwrap_or(first_page.page.content.len()),
        );
        trades.extend(first_page.page.content);

        tracing::debug!(
            page = 1,
            total_pages = total_pages.max(1),
            "downloaded margin trades page"
        );

        if total_pages <= 1 {
            return Ok(trades);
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
                        retry_page_request("margin trades", page + 1, pacer, timeout, || {
                            let client = client.clone();
                            let business_date = business_date.clone();
                            async move {
                                client
                                    .margin_trades_report_with_timeout(
                                        Some(page),
                                        Some(500),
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
