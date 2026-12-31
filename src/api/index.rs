//! Index history queries and local atomic JSON downloads.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::time::Duration;

use tokio::task::JoinSet;

use crate::{
    Client, ClientError,
    api::{
        PathQueryBuilder,
        download::{
            CONSECUTIVE_ERRORS_TO_STOP, PageRequestPacer, is_upstream_request_error,
            retry_page_request, write_json_entries, write_json_entry,
        },
    },
    client::date::CivilDate,
    models::index::{IndexHistory, IndexHistoryResponse},
};

/// Estimated pretty-printed JSON size per index history record (bytes).
const ESTIMATED_BYTES_PER_INDEX_RECORD: usize = 360;

/// Builds the index history query path for `index_id` with optional pagination parameters.
fn index_history_path(index_id: u64, page: Option<u32>, size: Option<u32>) -> String {
    let base = format!("/api/nots/index/history/{index_id}");
    let mut qb = PathQueryBuilder::new(&base, 24);
    qb.push_opt_display("page", page);
    qb.push_opt_display("size", size);
    qb.finish()
}

/// Groups index history records by `YYYY-MM-DD` business date, sorting and deduplicating each date.
fn group_index_history_by_date(
    records: Vec<IndexHistory>,
) -> BTreeMap<String, Vec<IndexHistory>> {
    let mut grouped: BTreeMap<String, Vec<IndexHistory>> = BTreeMap::new();

    for record in records {
        if let Some(bucket) = grouped.get_mut(&record.business_date) {
            bucket.push(record);
        } else {
            grouped.insert(record.business_date.clone(), vec![record]);
        }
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
        self.index_history_with_timeout(index_id, page, size, None)
            .await
    }

    async fn index_history_with_timeout(
        &self,
        index_id: u64,
        page: Option<u32>,
        size: Option<u32>,
        timeout: Option<Duration>,
    ) -> Result<IndexHistoryResponse, ClientError> {
        let path = index_history_path(index_id, page, size);
        self.get_or_empty_array(&path, Some("/indices"), timeout)
            .await
    }

    /// Downloads the latest business date's history across all main and sector indices into an
    /// atomic date-named JSON file (`<business_date>.json`).
    ///
    /// Index IDs are discovered concurrently via [`Client::nepse_index`] and [`Client::sector_index`].
    /// If the service returns no records, an empty JSON array is saved using the local current date.
    pub async fn download_today_index_history(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let cfg = self.pagination_config();
        let index_ids = self.all_index_ids().await?;
        let pacer = PageRequestPacer::new(cfg.request_interval);
        let mut pending = JoinSet::new();
        let mut next_index = 0;
        let mut latest_records = Vec::with_capacity(index_ids.len());

        while next_index < index_ids.len() || !pending.is_empty() {
            while next_index < index_ids.len() && pending.len() < cfg.max_concurrent_pages {
                let index_id = index_ids[next_index];
                let client = self.clone();
                let pacer = pacer.clone();
                let timeout = cfg.page_timeout;
                pending.spawn(async move {
                    let response =
                        retry_page_request("index history", 1, pacer, timeout, || {
                            let client = client.clone();
                            async move {
                                client
                                    .index_history_with_timeout(index_id, None, Some(1), Some(timeout))
                                    .await
                            }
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

        // `YYYY-MM-DD` keys sort chronologically in `BTreeMap`, so the last entry is the latest date.
        let (date, records) = group_index_history_by_date(latest_records)
            .into_iter()
            .next_back()
            .unwrap_or_else(|| (CivilDate::today_local().to_string(), Vec::new()));

        let index_count = records.len();
        let estimated = index_count.saturating_mul(ESTIMATED_BYTES_PER_INDEX_RECORD);
        write_json_entry(directory.as_ref(), date.clone(), records, estimated).await?;
        tracing::info!(date = %date, index_count, "saved index history");

        Ok(())
    }

    /// Downloads available history for all main and sector indices into atomic date-named JSON
    /// files (`<business_date>.json`).
    ///
    /// Pipelines requests across all discovered indices through one bounded worker pool and
    /// shared pacer so worker slots never stall between index boundaries, then groups records by
    /// business date and writes all files atomically in one blocking I/O batch.
    ///
    /// If subsequent upstream page requests fail (for example, once older pages become
    /// unavailable after consecutive request errors), already-fetched records are still saved
    /// and the earliest available date is logged. If no records were retrieved at all, or on
    /// authentication / local I/O errors, the error is returned.
    pub async fn download_index_history(
        &self,
        directory: impl AsRef<Path>,
    ) -> Result<(), ClientError> {
        let cfg = self.pagination_config();
        let index_ids = self.all_index_ids().await?;
        let pacer = PageRequestPacer::new(cfg.request_interval);

        // Work queue holds `(index_id, page)`: `None` fetches page 1 and discovers `total_pages`.
        let mut queue: VecDeque<(u64, Option<u32>)> =
            index_ids.iter().copied().map(|id| (id, None)).collect();
        let mut pending = JoinSet::new();
        let mut all_records = Vec::new();
        let mut consecutive_request_errors: u8 = 0;
        let mut failed_requests: usize = 0;
        let mut last_error: Option<ClientError> = None;

        while !queue.is_empty() || !pending.is_empty() {
            while pending.len() < cfg.max_concurrent_pages {
                let Some((index_id, page)) = queue.pop_front() else {
                    break;
                };
                let client = self.clone();
                let pacer = pacer.clone();
                let timeout = cfg.page_timeout;
                let log_page = page.map_or(1, |p| p + 1);
                pending.spawn(async move {
                    let response =
                        retry_page_request("index history", log_page, pacer, timeout, || {
                            let client = client.clone();
                            async move {
                                client
                                    .index_history_with_timeout(
                                        index_id,
                                        page,
                                        Some(500),
                                        Some(timeout),
                                    )
                                    .await
                            }
                        })
                        .await;
                    (index_id, page, response)
                });
            }

            let Some(result) = pending.join_next().await else {
                break;
            };
            let (index_id, page, response) = result?;

            match response {
                Ok(response) => {
                    consecutive_request_errors = 0;
                    if page.is_none() {
                        if let Ok(total_elements) = usize::try_from(response.total_elements) {
                            all_records.reserve(total_elements);
                        }
                        for next_page in 1..response.total_pages {
                            queue.push_back((index_id, Some(next_page)));
                        }
                        tracing::debug!(
                            index_id,
                            page = 1,
                            total_pages = response.total_pages.max(1),
                            "downloaded index history page"
                        );
                    } else {
                        tracing::debug!(
                            index_id,
                            page = page.unwrap_or(0) + 1,
                            total_pages = response.total_pages,
                            "downloaded index history page"
                        );
                    }
                    all_records.extend(response.content);
                }
                Err(error) if is_upstream_request_error(&error) => {
                    consecutive_request_errors = consecutive_request_errors.saturating_add(1);
                    failed_requests += 1;
                    let page_num = page.map_or(1, |p| p + 1);
                    tracing::warn!(
                        index_id,
                        page = page_num,
                        consecutive_request_errors,
                        limit = CONSECUTIVE_ERRORS_TO_STOP,
                        error = %error,
                        "index history page request failed"
                    );

                    // Drop older queued pages for this index once a subsequent page fails.
                    if let Some(failed_page) = page {
                        queue.retain(|&(queued_id, queued_page)| {
                            !(queued_id == index_id
                                && queued_page.is_some_and(|p| p > failed_page))
                        });
                    }

                    last_error = Some(error);

                    if consecutive_request_errors >= CONSECUTIVE_ERRORS_TO_STOP {
                        queue.clear();
                        pending.abort_all();
                        break;
                    }
                }
                Err(error) => return Err(error),
            }
        }

        if all_records.is_empty()
            && let Some(error) = last_error
        {
            return Err(error);
        }

        let grouped = group_index_history_by_date(all_records);
        let file_count = grouped.len();
        let earliest_date = grouped.keys().next().cloned();
        let latest_date = grouped.keys().next_back().cloned();
        let estimated_per_file = index_ids
            .len()
            .saturating_mul(ESTIMATED_BYTES_PER_INDEX_RECORD);
        let entries: Vec<(String, Vec<IndexHistory>)> = grouped.into_iter().collect();

        write_json_entries(directory.as_ref(), entries, estimated_per_file).await?;

        if failed_requests > 0 {
            tracing::warn!(
                date_files = file_count,
                earliest_date = earliest_date.as_deref().unwrap_or("none"),
                latest_date = latest_date.as_deref().unwrap_or("none"),
                failed_requests,
                last_error = last_error.as_ref().map(ToString::to_string).unwrap_or_default(),
                "index history stopped after subsequent request errors; data is available up to earliest_date only"
            );
        } else {
            tracing::info!(
                date_files = file_count,
                earliest_date = earliest_date.as_deref().unwrap_or("none"),
                latest_date = latest_date.as_deref().unwrap_or("none"),
                "saved index history; data is available up to earliest_date only"
            );
        }

        Ok(())
    }

    /// Collects all unique main and sector index IDs in ascending order concurrently.
    async fn all_index_ids(&self) -> Result<Vec<u64>, ClientError> {
        let (nepse_indices, sector_indices) =
            crate::client::try_join2(self.nepse_index(), self.sector_index()).await?;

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
