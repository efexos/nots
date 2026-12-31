//! Shared retry pacing and atomic JSON download persistence via `persistx`.

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use persistx::{Durability, EnvelopeMode, Format, PersistDir, PersistOptions};
use serde::Serialize;
use tokio::time::Instant;

use crate::ClientError;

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

/// Lightweight deterministic-free +/-15% jitter factor in basis points (`850..=1150`).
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

/// Retries transient transport and upstream throttle failures with jittered exponential backoff.
///
/// The shared pacer spaces request starts while allowing page requests to remain concurrent.
/// When a page receives a retryable HTTP status (such as NEPSE's rate-limit `404`, `429`, or
/// `5xx`), the shared pacer is deferred (honoring any `Retry-After` header) so concurrent
/// workers cool down together before resuming. Authorization and decoding errors return
/// immediately.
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

    fn status_err(code: u16) -> ClientError {
        ClientError::HttpError(reqkit::HttpError::Status(Box::new(StatusError::new(
            StatusCode::from_u16(code).unwrap(),
            HeaderMap::new(),
            Bytes::new(),
        ))))
    }

    #[test]
    fn classifies_retryable_status_and_non_retryable_errors() {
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
            classify_retryable_error(&ClientError::HttpError(reqkit::HttpError::Timeout)),
            Some(RetryKind::Transport)
        );
        assert_eq!(classify_retryable_error(&status_err(400)), None);
        assert_eq!(classify_retryable_error(&ClientError::Unauthorized), None);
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
