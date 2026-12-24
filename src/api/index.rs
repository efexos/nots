//! Index history queries and local downloads.

use crate::{
    Client, ClientError,
    api::{
        build_query,
        download::{MAX_CONCURRENT_PAGE_REQUESTS, PageRequestPacer, retry_page_request},
    },
    models::index::{IndexHistory, IndexHistoryResponse},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use tokio::task::JoinSet;

/// Builds the index history query path for `index_id` with optional pagination parameters.
fn index_history_path(index_id: u64, page: Option<u32>, size: Option<u32>) -> String {
    let page = page.map(|page| page.to_string());
    let size = size.map(|size| size.to_string());
    let query = build_query(&[("page", page.as_deref()), ("size", size.as_deref())]);

    if query.is_empty() {
        format!("/api/nots/index/history/{index_id}")
    } else {
        format!("/api/nots/index/history/{index_id}?{query}")
    }
}

/// Groups index history records by `YYYY-MM-DD` business date, sorting and deduplicating each date.
fn group_index_history_by_date(
    records: Vec<IndexHistory>,
) -> BTreeMap<String, Vec<IndexHistory>> {
    let mut grouped: BTreeMap<String, Vec<IndexHistory>> = BTreeMap::new();

    for record in records {
        grouped
            .entry(record.business_date.clone())
            .or_default()
            .push(record);
    }

    // Keep each business date's output deterministic and guard against duplicate rows
    // across shifting pagination boundaries during live downloads.
    for date_records in grouped.values_mut() {
        date_records.sort_unstable_by_key(|record| (record.exchange_index_id, record.id));
        date_records.dedup_by_key(|record| record.id);
    }

    grouped
}

impl Client {
    /// Returns one page of historical records for a main index or sub-index `index_id`
    /// (from [`Client::nepse_index`] or [`Client::sector_index`]).
    ///
    /// `page` is zero-based when supplied.
    pub async fn index_history(
        &self,
        index_id: u64,
        page: Option<u32>,
        size: Option<u32>,
    ) -> Result<IndexHistoryResponse, ClientError> {
        let response: serde_json::Value = self
            .get(&index_history_path(index_id, page, size), Some("/indices"))
            .await?;

        // The exchange occasionally returns `[]` instead of an empty page object when no records exist.
        match response {
            serde_json::Value::Array(items) if items.is_empty() => {
                Ok(IndexHistoryResponse::default())
            }
            response => Ok(serde_json::from_value(response)?),
        }
    }

    /// Downloads the latest business date's history across all main and sector indices into a
    /// date-named JSON file (`<business_date>.json`).
    ///
    /// Index IDs are discovered from [`Client::nepse_index`] and [`Client::sector_index`].
    /// If the service returns no records, an empty JSON array is saved using the local current date.
    pub async fn download_today_index_history(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let index_ids = self.all_index_ids().await?;
        let pacer = PageRequestPacer::new();
        let mut pending = JoinSet::new();
        let mut next_index = 0;
        let mut latest_records = Vec::with_capacity(index_ids.len());

        while next_index < index_ids.len() || !pending.is_empty() {
            while next_index < index_ids.len() && pending.len() < MAX_CONCURRENT_PAGE_REQUESTS {
                let index_id = index_ids[next_index];
                let client = self.clone();
                let pacer = pacer.clone();
                pending.spawn(async move {
                    let response = retry_page_request("index history", 1, pacer, || {
                        let client = client.clone();
                        async move { client.index_history(index_id, None, Some(1)).await }
                    })
                    .await;
                    (index_id, response)
                });
                next_index += 1;
            }

            let Some(result) = pending.join_next().await else {
                break;
            };
            let (index_id, response) = result?;
            let response = response?;
            tracing::debug!(
                index_id,
                record_count = response.content.len(),
                "downloaded latest index history page"
            );
            latest_records.extend(response.content);
        }

        let directory = directory.as_ref();
        tokio::fs::create_dir_all(directory).await?;

        // `YYYY-MM-DD` keys sort chronologically in `BTreeMap`, so the last entry is the latest date.
        let (date, records) = group_index_history_by_date(latest_records)
            .into_iter()
            .next_back()
            .unwrap_or_else(|| (crate::client::date::CivilDate::today_local().to_string(), Vec::new()));

        let file_path = directory.join(format!("{date}.json"));
        let content = serde_json::to_vec_pretty(&records)?;
        tokio::fs::write(file_path, content).await?;
        tracing::info!(
            date = %date,
            index_count = records.len(),
            "saved index history"
        );

        Ok(())
    }

    /// Downloads the full history for all main and sector indices into date-named JSON files
    /// (`<business_date>.json`).
    ///
    /// Index IDs are discovered from [`Client::nepse_index`] and [`Client::sector_index`].
    /// All pages for every index are fetched with bounded concurrency and retry pacing, grouped
    /// by business date, and written as pretty-printed JSON files sorted by `exchange_index_id`.
    pub async fn download_index_history(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let index_ids = self.all_index_ids().await?;
        let pacer = PageRequestPacer::new();
        let mut all_records = Vec::new();

        for index_id in index_ids {
            let records = self.fetch_all_history_for_index(index_id, &pacer).await?;
            tracing::info!(
                index_id,
                record_count = records.len(),
                "fetched index history"
            );
            all_records.extend(records);
        }

        let directory = directory.as_ref();
        tokio::fs::create_dir_all(directory).await?;

        for (business_date, date_records) in group_index_history_by_date(all_records) {
            let file_path = directory.join(format!("{business_date}.json"));
            let content = serde_json::to_vec_pretty(&date_records)?;
            tokio::fs::write(file_path, content).await?;
            tracing::info!(
                date = %business_date,
                index_count = date_records.len(),
                "saved index history"
            );
        }

        Ok(())
    }

    /// Collects all unique main and sector index IDs in ascending order.
    async fn all_index_ids(&self) -> Result<Vec<u64>, ClientError> {
        let nepse_indices = self.nepse_index().await?;
        let sector_indices = self.sector_index().await?;

        let mut index_ids = BTreeSet::new();
        for snapshot in nepse_indices {
            // `/api/nots/nepse-index` may omit `exchangeIndexId`, in which case `id` is the index ID.
            index_ids.insert(snapshot.exchange_index_id.unwrap_or(snapshot.id));
        }
        for sector in sector_indices {
            index_ids.insert(u64::from(sector.id));
        }

        Ok(index_ids.into_iter().collect())
    }

    /// Fetches all pages of history for one `index_id`, preserving page order.
    ///
    /// The first page reveals the total page count. Remaining pages are fetched concurrently,
    /// with no more than [`MAX_CONCURRENT_PAGE_REQUESTS`] requests in flight at a time.
    async fn fetch_all_history_for_index(
        &self,
        index_id: u64,
        pacer: &PageRequestPacer,
    ) -> Result<Vec<IndexHistory>, ClientError> {
        let first_page = retry_page_request("index history", 1, pacer.clone(), || {
            let client = self.clone();
            async move { client.index_history(index_id, None, Some(500)).await }
        })
        .await?;

        let total_pages = first_page.total_pages;
        let mut records = first_page.content;
        let mut next_page = 1;
        let mut pending = JoinSet::new();
        let mut page_results = Vec::with_capacity(total_pages.saturating_sub(1) as usize);

        tracing::debug!(
            index_id,
            page = 1,
            total_pages = total_pages.max(1),
            "downloaded index history page"
        );

        while next_page < total_pages || !pending.is_empty() {
            while next_page < total_pages && pending.len() < MAX_CONCURRENT_PAGE_REQUESTS {
                let page = next_page;
                let client = self.clone();
                let pacer = pacer.clone();
                pending.spawn(async move {
                    let response = retry_page_request("index history", page + 1, pacer, || {
                        let client = client.clone();
                        async move { client.index_history(index_id, Some(page), Some(500)).await }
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
            tracing::debug!(
                index_id,
                page = page + 1,
                total_pages,
                "downloaded index history page"
            );
        }

        page_results.sort_unstable_by_key(|(page, _)| *page);
        for (_, page_records) in page_results {
            records.extend(page_records);
        }

        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::{group_index_history_by_date, index_history_path};
    use crate::models::index::IndexHistory;

    fn sample_record(id: u64, business_date: &str, exchange_index_id: u64) -> IndexHistory {
        IndexHistory {
            id,
            business_date: business_date.to_owned(),
            exchange_index_id,
            closing_index: 2800.0,
            open_index: 2790.0,
            high_index: 2810.0,
            low_index: 2785.0,
            fifty_two_week_high: 3000.0,
            fifty_two_week_low: 2400.0,
            turnover_value: 1_000_000.0,
            turnover_volume: 10_000,
            total_transaction: 500,
            abs_change: 10.0,
            percentage_change: 0.36,
        }
    }

    #[test]
    fn index_history_path_formats_optional_pagination() {
        assert_eq!(
            index_history_path(58, None, None),
            "/api/nots/index/history/58"
        );
        assert_eq!(
            index_history_path(58, None, Some(500)),
            "/api/nots/index/history/58?size=500"
        );
        assert_eq!(
            index_history_path(58, Some(8), None),
            "/api/nots/index/history/58?page=8"
        );
        assert_eq!(
            index_history_path(58, Some(8), Some(20)),
            "/api/nots/index/history/58?page=8&size=20"
        );
    }

    #[test]
    fn group_index_history_by_date_groups_sorts_and_deduplicates() {
        let grouped = group_index_history_by_date(vec![
            sample_record(2, "2026-04-08", 58),
            sample_record(1, "2026-04-08", 51),
            sample_record(2, "2026-04-08", 58),
            sample_record(3, "2026-04-07", 58),
        ]);

        assert_eq!(grouped.len(), 2);
        assert_eq!(
            grouped["2026-04-08"]
                .iter()
                .map(|record| record.exchange_index_id)
                .collect::<Vec<_>>(),
            vec![51, 58]
        );
        assert_eq!(grouped["2026-04-07"].len(), 1);
        assert_eq!(
            grouped.keys().next_back().map(String::as_str),
            Some("2026-04-08")
        );
    }
}
