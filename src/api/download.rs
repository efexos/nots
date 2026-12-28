//! Shared retry policy for read-only paginated downloads.

use crate::ClientError;
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::Instant};

/// Maximum number of concurrent page requests allowed during paginated downloads.
pub(super) const MAX_CONCURRENT_PAGE_REQUESTS: usize = 3;
/// Total attempts (initial try plus retries) before failing a page request.
const MAX_PAGE_REQUEST_ATTEMPTS: u8 = 6;
/// Minimum interval between consecutive page request starts across concurrent tasks.
const PAGE_REQUEST_INTERVAL: Duration = Duration::from_millis(100);
/// Per-attempt timeout for a single paginated page request so stalled connections recover quickly.
const PAGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Base exponential backoff for transient transport errors.
const TRANSPORT_BACKOFF_BASE_MS: u64 = 250;
/// Base exponential backoff for upstream throttling and transient HTTP status responses.
const STATUS_BACKOFF_BASE_MS: u64 = 1_000;

/// Spaces request starts without serializing the requests themselves.
#[derive(Clone)]
pub(super) struct PageRequestPacer {
    next_request_at: Arc<Mutex<Instant>>,
}

impl PageRequestPacer {
    /// Creates a pacer ready to schedule the first request immediately.
    pub(super) fn new() -> Self {
        Self {
            next_request_at: Arc::new(Mutex::new(Instant::now())),
        }
    }

    /// Reserves the next request slot and sleeps until its scheduled start time.
    async fn wait_turn(&self) {
        let delay = {
            let mut next_request_at = self.next_request_at.lock().await;
            let now = Instant::now();
            let scheduled = (*next_request_at).max(now);
            *next_request_at = scheduled + PAGE_REQUEST_INTERVAL;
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
    async fn defer(&self, duration: Duration) {
        let mut next_request_at = self.next_request_at.lock().await;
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
    /// Computes the exponential backoff delay for zero-based `retry` attempt.
    fn backoff(self, retry: u8) -> Duration {
        let base_ms = match self {
            Self::Transport => TRANSPORT_BACKOFF_BASE_MS,
            Self::Status => STATUS_BACKOFF_BASE_MS,
        };
        Duration::from_millis(base_ms * (1 << retry))
    }
}

/// Retries transient transport and upstream throttle failures with bounded exponential backoff.
///
/// The shared pacer spaces request starts while allowing page requests to remain concurrent.
/// When a page receives a retryable HTTP status (such as NEPSE's rate-limit `404`, `429`, or
/// `5xx`), the shared pacer is deferred so concurrent workers cool down together before
/// resuming. Authorization and decoding errors are returned immediately.
pub(super) async fn retry_page_request<T, Request, RequestFuture>(
    operation: &'static str,
    page: u32,
    pacer: PageRequestPacer,
    mut request: Request,
) -> Result<T, ClientError>
where
    Request: FnMut() -> RequestFuture,
    RequestFuture: Future<Output = Result<T, ClientError>>,
{
    let mut retry = 0;

    loop {
        pacer.wait_turn().await;

        let outcome = match tokio::time::timeout(PAGE_REQUEST_TIMEOUT, request()).await {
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

                let backoff = kind.backoff(retry);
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
                    RetryKind::Status => pacer.defer(backoff).await,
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
        ClientError::HttpError(
            reqkit::HttpError::Client(_)
            | reqkit::HttpError::Hyper(_)
            | reqkit::HttpError::Io(_)
            | reqkit::HttpError::Timeout,
        ) => Some(RetryKind::Transport),
        ClientError::HttpError(reqkit::HttpError::Status(status))
            if matches!(*status, 404 | 408 | 429 | 500..=599) =>
        {
            Some(RetryKind::Status)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    #[test]
    fn classifies_retryable_status_and_non_retryable_errors() {
        assert_eq!(
            classify_retryable_error(&ClientError::HttpError(reqkit::HttpError::Status(404))),
            Some(RetryKind::Status)
        );
        assert_eq!(
            classify_retryable_error(&ClientError::HttpError(reqkit::HttpError::Status(429))),
            Some(RetryKind::Status)
        );
        assert_eq!(
            classify_retryable_error(&ClientError::HttpError(reqkit::HttpError::Status(503))),
            Some(RetryKind::Status)
        );
        assert_eq!(
            classify_retryable_error(&ClientError::HttpError(reqkit::HttpError::Timeout)),
            Some(RetryKind::Transport)
        );
        assert_eq!(
            classify_retryable_error(&ClientError::HttpError(reqkit::HttpError::Status(400))),
            None
        );
        assert_eq!(classify_retryable_error(&ClientError::Unauthorized), None);
    }

    #[tokio::test]
    async fn retries_transient_404_and_succeeds() {
        let pacer = PageRequestPacer::new();
        let attempts = Arc::new(AtomicU8::new(0));
        let attempts_ref = Arc::clone(&attempts);

        let result = retry_page_request("floorsheet", 97, pacer, || {
            let attempts = Arc::clone(&attempts_ref);
            async move {
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    Err(ClientError::HttpError(reqkit::HttpError::Status(404)))
                } else {
                    Ok("ok")
                }
            }
        })
        .await;

        assert_eq!(result.expect("should succeed on retry"), "ok");
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }
}
