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
}

/// Retries transient transport failures with bounded exponential backoff.
///
/// The shared pacer spaces request starts while allowing page requests to remain concurrent.
/// Read-only exchange requests can be retried safely; authorization, status, and decoding
/// errors are returned immediately.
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

        match request().await {
            Err(error)
                if retry < MAX_PAGE_REQUEST_ATTEMPTS - 1
                    && is_transient_transport_error(&error) =>
            {
                let backoff = Duration::from_millis(250 * (1 << retry));
                tracing::warn!(
                    operation,
                    page,
                    attempt = retry + 1,
                    max_attempts = MAX_PAGE_REQUEST_ATTEMPTS,
                    backoff_ms = backoff.as_millis(),
                    error = ?error,
                    "transient page request failed; retrying"
                );
                tokio::time::sleep(backoff).await;
                retry += 1;
            }
            Err(error) if is_transient_transport_error(&error) => {
                tracing::error!(
                    operation,
                    page,
                    attempts = MAX_PAGE_REQUEST_ATTEMPTS,
                    error = ?error,
                    "page request failed after all retries"
                );
                return Err(error);
            }
            result => return result,
        }
    }
}

/// Returns `true` for network, protocol, I/O, or timeout failures safe to retry on GET/read-only POSTs.
fn is_transient_transport_error(error: &ClientError) -> bool {
    matches!(
        error,
        ClientError::HttpError(
            reqkit::HttpError::Client(_)
                | reqkit::HttpError::Hyper(_)
                | reqkit::HttpError::Io(_)
                | reqkit::HttpError::Timeout
        )
    )
}
