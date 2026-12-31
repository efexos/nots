//! Shared retry pacing, historical cutoff tracking, and atomic JSON persistence via `persistx`.

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use persistx::{Durability, EnvelopeMode, Format, PersistDir, PersistOptions};
use serde::Serialize;
use tokio::time::Instant;

use crate::ClientError;

/// Number of consecutive empty dates before backward historical downloads conclude that no
/// older data is available.
pub(super) const EMPTY_DATES_TO_STOP: u8 = 20;
/// Number of consecutive upstream request errors before historical downloads conclude that
/// data is only available up to the earliest downloaded date.
pub(super) const CONSECUTIVE_ERRORS_TO_STOP: u8 = 3;

/// Total attempts (initial try plus retries) before failing a page request.
const MAX_PAGE_REQUEST_ATTEMPTS: u8 = 6;
/// Base exponential backoff for transient transport errors.
const TRANSPORT_BACKOFF_BASE_MS: u64 = 250;
/// Base exponential backoff for upstream throttling and transient HTTP status responses.
const STATUS_BACKOFF_BASE_MS: u64 = 1_000;
/// Maximum backoff ceiling for a single retry wait (including `Retry-After`).
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(30);
/// File permissions for exported market-data JSON files (`rw-r--r--`).
const DATA_JSON_FILE_MODE: u32 = 0o644;

/// Spaces request starts without serializing the requests themselves.
///
/// Uses a fast synchronous mutex (locked only for nanoseconds, never held across `.await`).
#[derive(Clone)]
pub(super) struct PageRequestPacer {
    next_request_at: Arc<Mutex<Instant>>,
    interval: Duration,
}

impl PageRequestPacer {
    /// Creates a pacer ready to schedule the first request immediately.
    pub(super) fn new(interval: Duration) -> Self {
        Self {
            next_request_at: Arc::new(Mutex::new(Instant::now())),
            interval,
        }
    }

    /// Reserves the next request slot and sleeps until its scheduled start time.
    async fn wait_turn(&self) {
        let delay = {
            let mut next_request_at = self
                .next_request_at
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let now = Instant::now();
            let scheduled = (*next_request_at).max(now);
            *next_request_at = scheduled + self.interval;
            scheduled.saturating_duration_since(now)
        };

        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
    }

    /// Pushes the shared request schedule forward so concurrent tasks cool down together.
    ///
    /// Using `max` ensures overlapping retries from the same burst share one cooldown window
    /// rather than stacking their delays additively.
    fn defer(&self, duration: Duration) {
        let mut next_request_at = self
            .next_request_at
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let resume_at = Instant::now() + duration;
        if resume_at > *next_request_at {
            *next_request_at = resume_at;
        }
    }
}

/// Classification of errors that are safe to retry on read-only paginated requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RetryKind {
    /// Connection drop, TLS EOF, I/O error, or request timeout on a single request.
    Transport,
    /// Upstream throttling or transient server status (NEPSE returns `404` under burst load).
    Status,
}

impl RetryKind {
    /// Computes jittered exponential backoff for zero-based `retry` attempt, respecting any
    /// server-provided `Retry-After` hint.
    fn backoff(self, retry: u8, retry_after: Option<Duration>) -> Duration {
        let base_ms = match self {
            Self::Transport => TRANSPORT_BACKOFF_BASE_MS,
            Self::Status => STATUS_BACKOFF_BASE_MS,
        };
        let raw_ms = base_ms.saturating_mul(1u64 << retry.min(10));
        let jitter_bps = jitter_basis_points(retry); // 850..=1150 (+/-15%)
        let jittered_ms = raw_ms.saturating_mul(jitter_bps) / 1000;
        let computed = Duration::from_millis(jittered_ms);

        match retry_after {
            Some(ra) => ra.max(computed).min(MAX_RETRY_BACKOFF),
            None => computed.min(MAX_RETRY_BACKOFF),
        }
    }
}

/// Lightweight +/-15% jitter factor in basis points (`850..=1150`).
fn jitter_basis_points(retry: u8) -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0u64, |d| d.subsec_nanos() as u64);
    let mut x = nanos ^ (u64::from(retry).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    850 + (x % 301)
}

/// Returns `true` when the upstream server explicitly rejected a queried business date as
/// outside its valid historical retention window (for example, NEPSE's HTTP `500` response
/// `"Searched Date is not valid."` for dates older than one year).
pub(super) fn is_invalid_date_error(error: &ClientError) -> bool {
    let ClientError::HttpError(http_err) = error else {
        return false;
    };
    let Some(status_err) = http_err.status_error() else {
        return false;
    };
    let Ok(body) = status_err.text() else {
        return false;
    };
    let lower = body.to_ascii_lowercase();
    lower.contains("searched date is not valid")
        || lower.contains("date is not valid")
        || lower.contains("invalid date")
}

/// Returns `true` for upstream HTTP or empty-body request failures that may indicate an
/// exchange historical retention cutoff, as opposed to local I/O, persistence, or auth errors.
pub(super) fn is_upstream_request_error(error: &ClientError) -> bool {
    matches!(
        error,
        ClientError::HttpError(_) | ClientError::EmptyResponseBody
    )
}

/// Reason a backward historical date walk stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HistoryStopReason {
    /// Reached [`EMPTY_DATES_TO_STOP`] consecutive dates with no saved records.
    ConsecutiveNoData,
    /// Reached [`CONSECUTIVE_ERRORS_TO_STOP`] consecutive upstream request errors.
    ConsecutiveRequestErrors,
}

/// Tracks downloaded date boundaries and consecutive empty/error streaks while walking backward
/// through historical business dates.
pub(super) struct HistoryWalkTracker {
    latest_saved_date: String,
    earliest_saved_date: String,
    saved_dates: usize,
    consecutive_no_data: u8,
    consecutive_request_errors: u8,
    last_error: Option<String>,
}

impl HistoryWalkTracker {
    /// Starts tracking after the latest available business date has been saved.
    pub(super) fn new(latest_business_date: String) -> Self {
        Self {
            earliest_saved_date: latest_business_date.clone(),
            latest_saved_date: latest_business_date,
            saved_dates: 1,
            consecutive_no_data: 0,
            consecutive_request_errors: 0,
            last_error: None,
        }
    }

    /// Records a newly saved historical business date and resets all failure/empty streaks.
    pub(super) fn record_saved(&mut self, date: String) {
        self.earliest_saved_date = date;
        self.saved_dates += 1;
        self.consecutive_no_data = 0;
        self.consecutive_request_errors = 0;
    }

    /// Records an empty response for a date (holiday, weekend, or past history boundary).
    ///
    /// Returns `Some(HistoryStopReason::ConsecutiveNoData)` when the empty-date threshold is hit.
    pub(super) fn record_empty(&mut self) -> Option<HistoryStopReason> {
        self.consecutive_no_data = self.consecutive_no_data.saturating_add(1);
        self.consecutive_request_errors = 0;
        if self.consecutive_no_data >= EMPTY_DATES_TO_STOP {
            Some(HistoryStopReason::ConsecutiveNoData)
        } else {
            None
        }
    }

    /// Records an upstream request failure for a historical date.
    ///
    /// Returns `Some(HistoryStopReason::ConsecutiveRequestErrors)` once consecutive request
    /// errors reach [`CONSECUTIVE_ERRORS_TO_STOP`], or `Some(HistoryStopReason::ConsecutiveNoData)`
    /// if alternating empty and failing dates reach [`EMPTY_DATES_TO_STOP`].
    pub(super) fn record_request_error(&mut self, error: &ClientError) -> Option<HistoryStopReason> {
        self.consecutive_request_errors = self.consecutive_request_errors.saturating_add(1);
        self.consecutive_no_data = self.consecutive_no_data.saturating_add(1);
        self.last_error = Some(error.to_string());

        if self.consecutive_request_errors >= CONSECUTIVE_ERRORS_TO_STOP {
            Some(HistoryStopReason::ConsecutiveRequestErrors)
        } else if self.consecutive_no_data >= EMPTY_DATES_TO_STOP {
            Some(HistoryStopReason::ConsecutiveNoData)
        } else {
            None
        }
    }

    pub(super) fn latest_saved_date(&self) -> &str {
        &self.latest_saved_date
    }

    pub(super) fn earliest_saved_date(&self) -> &str {
        &self.earliest_saved_date
    }

    pub(super) const fn saved_dates(&self) -> usize {
        self.saved_dates
    }

    pub(super) const fn consecutive_no_data(&self) -> u8 {
        self.consecutive_no_data
    }

    pub(super) const fn consecutive_request_errors(&self) -> u8 {
        self.consecutive_request_errors
    }

    pub(super) fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }
}

/// Retries transient transport and upstream throttle failures with jittered exponential backoff.
///
/// The shared pacer spaces request starts while allowing page requests to remain concurrent.
/// When a page receives a retryable HTTP status (such as NEPSE's rate-limit `404`, `429`, or
/// `5xx`), the shared pacer is deferred (honoring any `Retry-After` header) so concurrent
/// workers cool down together before resuming. Permanent server date-range rejections (such as
/// `"Searched Date is not valid."`), authorization errors, and decoding errors return immediately.
pub(super) async fn retry_page_request<T, Request, RequestFuture>(
    operation: &'static str,
    page: u32,
    pacer: PageRequestPacer,
    page_timeout: Duration,
    mut request: Request,
) -> Result<T, ClientError>
where
    Request: FnMut() -> RequestFuture,
    RequestFuture: Future<Output = Result<T, ClientError>>,
{
    let mut retry = 0;

    loop {
        pacer.wait_turn().await;

        let outcome = match tokio::time::timeout(page_timeout, request()).await {
            Ok(result) => result,
            Err(_) => Err(ClientError::HttpError(reqkit::HttpError::Timeout)),
        };

        match outcome {
            Err(error) => {
                let Some(kind) = classify_retryable_error(&error) else {
                    return Err(error);
                };

                if retry >= MAX_PAGE_REQUEST_ATTEMPTS - 1 {
                    tracing::error!(
                        operation,
                        page,
                        attempts = MAX_PAGE_REQUEST_ATTEMPTS,
                        error = ?error,
                        "page request failed after all retries"
                    );
                    return Err(error);
                }

                let backoff = kind.backoff(retry, error.retry_after());
                tracing::warn!(
                    operation,
                    page,
                    attempt = retry + 1,
                    max_attempts = MAX_PAGE_REQUEST_ATTEMPTS,
                    backoff_ms = backoff.as_millis(),
                    error = ?error,
                    "transient page request failed; retrying"
                );

                match kind {
                    RetryKind::Status => pacer.defer(backoff),
                    RetryKind::Transport => tokio::time::sleep(backoff).await,
                }
                retry += 1;
            }
            Ok(value) => return Ok(value),
        }
    }
}

/// Classifies failures that are safe to retry on known paginated GET/read-only POST endpoints.
fn classify_retryable_error(error: &ClientError) -> Option<RetryKind> {
    if is_invalid_date_error(error) {
        return None;
    }

    match error {
        ClientError::HttpError(err) => {
            if let Some(status) = err.status() {
                if matches!(status.as_u16(), 404 | 408 | 429 | 500..=599) {
                    return Some(RetryKind::Status);
                }
                return None;
            }
            if err.is_retryable()
                || matches!(
                    err,
                    reqkit::HttpError::Client(_) | reqkit::HttpError::Hyper(_)
                )
            {
                return Some(RetryKind::Transport);
            }
            None
        }
        _ => None,
    }
}

/// Pretty-printed JSON [`persistx::Format`] with upfront buffer preallocation to minimize
/// `Vec` growth reallocations when exporting large market-data arrays.
#[derive(Clone, Copy)]
struct JsonPrettyFormat {
    initial_capacity: usize,
}

impl JsonPrettyFormat {
    const fn new(initial_capacity: usize) -> Self {
        Self { initial_capacity }
    }
}

impl<T: Serialize> Format<T> for JsonPrettyFormat {
    type Error = serde_json::Error;

    fn encode(&self, value: &T) -> Result<Vec<u8>, Self::Error> {
        let mut buf = Vec::with_capacity(self.initial_capacity);
        serde_json::to_writer_pretty(&mut buf, value)?;
        Ok(buf)
    }

    fn decode(&self, _bytes: &[u8]) -> Result<T, Self::Error> {
        unreachable!("JsonPrettyFormat is write-only for market data exports")
    }

    fn default_envelope_mode(&self) -> EnvelopeMode {
        EnvelopeMode::Raw
    }
}

/// Atomically writes one pretty-printed `<key>.json` file via [`persistx::PersistDir`] on
/// Tokio's blocking pool (validating `key` against path traversal and avoiding worker stalls).
pub(super) async fn write_json_entry<T>(
    directory: &Path,
    key: String,
    value: T,
    estimated_bytes: usize,
) -> Result<(), ClientError>
where
    T: Serialize + Send + 'static,
{
    let dir_path = directory.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let options = PersistOptions::new()
            .with_durability(Durability::Fast)
            .with_file_mode(DATA_JSON_FILE_MODE);
        let dir = PersistDir::from_dir_with_format(dir_path, JsonPrettyFormat::new(estimated_bytes))
            .with_extension(Some("json"))
            .with_options(options);
        dir.set(&key, &value)?;
        Ok::<(), ClientError>(())
    })
    .await?
}

/// Atomically writes a batch of pretty-printed `<key>.json` files in one blocking task via
/// [`persistx::PersistDir`].
pub(super) async fn write_json_entries<T>(
    directory: &Path,
    entries: Vec<(String, T)>,
    estimated_bytes_per_entry: usize,
) -> Result<(), ClientError>
where
    T: Serialize + Send + 'static,
{
    let dir_path = directory.to_path_buf();
    tokio::task::spawn_blocking(move || {
        if entries.is_empty() {
            std::fs::create_dir_all(&dir_path)?;
            return Ok(());
        }
        let options = PersistOptions::new()
            .with_durability(Durability::Fast)
            .with_file_mode(DATA_JSON_FILE_MODE);
        let dir = PersistDir::from_dir_with_format(
            dir_path,
            JsonPrettyFormat::new(estimated_bytes_per_entry),
        )
        .with_extension(Some("json"))
        .with_options(options);

        for (key, value) in entries {
            dir.set(&key, &value)?;
        }
        Ok::<(), ClientError>(())
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqkit::{Bytes, HeaderMap, StatusCode, StatusError};
    use std::sync::atomic::{AtomicU8, Ordering};

    fn status_err_with_body(code: u16, body: &'static [u8]) -> ClientError {
        ClientError::HttpError(reqkit::HttpError::Status(Box::new(StatusError::new(
            StatusCode::from_u16(code).unwrap(),
            HeaderMap::new(),
            Bytes::from_static(body),
        ))))
    }

    fn status_err(code: u16) -> ClientError {
        status_err_with_body(code, b"")
    }

    #[test]
    fn classifies_retryable_status_invalid_date_and_non_retryable_errors() {
        assert_eq!(
            classify_retryable_error(&status_err(404)),
            Some(RetryKind::Status)
        );
        assert_eq!(
            classify_retryable_error(&status_err(429)),
            Some(RetryKind::Status)
        );
        assert_eq!(
            classify_retryable_error(&status_err(503)),
            Some(RetryKind::Status)
        );
        assert_eq!(
            classify_retryable_error(&status_err(500)),
            Some(RetryKind::Status)
        );
        // NEPSE's 1-year historical boundary error must NOT be retried.
        let invalid_date = status_err_with_body(500, b"Searched Date is not valid.");
        assert!(is_invalid_date_error(&invalid_date));
        assert_eq!(classify_retryable_error(&invalid_date), None);
        assert!(is_upstream_request_error(&invalid_date));

        assert_eq!(
            classify_retryable_error(&ClientError::HttpError(reqkit::HttpError::Timeout)),
            Some(RetryKind::Transport)
        );
        assert_eq!(classify_retryable_error(&status_err(400)), None);
        assert_eq!(classify_retryable_error(&ClientError::Unauthorized), None);
        assert!(!is_upstream_request_error(&ClientError::Unauthorized));
        assert!(!is_upstream_request_error(&ClientError::Io(
            std::io::Error::other("disk full")
        )));
    }

    #[tokio::test]
    async fn retries_transient_404_and_succeeds() {
        let pacer = PageRequestPacer::new(Duration::from_millis(1));
        let attempts = Arc::new(AtomicU8::new(0));
        let attempts_ref = Arc::clone(&attempts);

        let result = retry_page_request(
            "floorsheet",
            97,
            pacer,
            Duration::from_secs(5),
            || {
                let attempts = Arc::clone(&attempts_ref);
                async move {
                    if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                        Err(status_err(404))
                    } else {
                        Ok("ok")
                    }
                }
            },
        )
        .await;

        assert_eq!(result.expect("should succeed on retry"), "ok");
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn invalid_date_error_fails_fast_without_retrying() {
        let pacer = PageRequestPacer::new(Duration::from_millis(1));
        let attempts = Arc::new(AtomicU8::new(0));
        let attempts_ref = Arc::clone(&attempts);

        let result = retry_page_request::<(), _, _>(
            "daily prices",
            1,
            pacer,
            Duration::from_secs(5),
            || {
                let attempts = Arc::clone(&attempts_ref);
                async move {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    Err(status_err_with_body(500, b"Searched Date is not valid."))
                }
            },
        )
        .await;

        assert!(result.is_err());
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn history_walk_tracker_stops_on_consecutive_errors_and_resets_on_success() {
        let mut tracker = HistoryWalkTracker::new("2026-12-31".to_owned());
        tracker.record_saved("2025-12-31".to_owned());
        assert_eq!(tracker.saved_dates(), 2);
        assert_eq!(tracker.earliest_saved_date(), "2025-12-31");

        let err = status_err_with_body(500, b"Searched Date is not valid.");
        // Single transient error followed by a valid date resets the error streak.
        assert_eq!(tracker.record_request_error(&err), None);
        assert_eq!(tracker.consecutive_request_errors(), 1);
        tracker.record_saved("2025-12-30".to_owned());
        assert_eq!(tracker.consecutive_request_errors(), 0);
        assert_eq!(tracker.earliest_saved_date(), "2025-12-30");

        // Three consecutive request errors stop cleanly at the earliest saved date.
        assert_eq!(tracker.record_request_error(&err), None);
        assert_eq!(tracker.record_request_error(&err), None);
        assert_eq!(
            tracker.record_request_error(&err),
            Some(HistoryStopReason::ConsecutiveRequestErrors)
        );
        assert_eq!(tracker.earliest_saved_date(), "2025-12-30");
        assert_eq!(tracker.latest_saved_date(), "2026-12-31");
        assert!(tracker.last_error().unwrap().contains("Searched Date is not valid."));
    }

    #[test]
    fn history_walk_tracker_stops_on_empty_dates_and_alternating_failures() {
        let mut empty_tracker = HistoryWalkTracker::new("2026-12-29".to_owned());
        for _ in 0..(EMPTY_DATES_TO_STOP - 1) {
            assert_eq!(empty_tracker.record_empty(), None);
        }
        assert_eq!(
            empty_tracker.record_empty(),
            Some(HistoryStopReason::ConsecutiveNoData)
        );

        // Alternating empty and error dates still terminate at EMPTY_DATES_TO_STOP.
        let err = status_err(500);
        let mut alt = HistoryWalkTracker::new("2026-12-29".to_owned());
        let mut stopped = None;
        for i in 0..EMPTY_DATES_TO_STOP {
            stopped = if i % 2 == 0 {
                alt.record_empty()
            } else {
                alt.record_request_error(&err)
            };
            if stopped.is_some() {
                break;
            }
        }
        assert_eq!(stopped, Some(HistoryStopReason::ConsecutiveNoData));
    }

    #[tokio::test]
    async fn atomic_json_writer_rejects_path_traversal_and_writes_valid_json() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nots-json-test-{}-{nanos}", std::process::id()));

        let err = write_json_entry(&dir, "../escape".to_owned(), vec![1u32, 2, 3], 32).await;
        assert!(matches!(err, Err(ClientError::PersistError(_))));

        write_json_entry(&dir, "2026-12-31".to_owned(), vec![1u32, 2, 3], 32)
            .await
            .unwrap();
        let raw = std::fs::read_to_string(dir.join("2026-12-31.json")).unwrap();
        let parsed: Vec<u32> = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed, vec![1, 2, 3]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
