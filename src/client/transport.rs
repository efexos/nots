//! HTTP request construction, authentication coordination, and zero-copy JSON decoding.
//!
//! Static browser and exchange headers are installed once on the underlying [`reqkit::HttpClient`]
//! via [`reqkit::HttpClientBuilder::default_headers`]. Each authenticated request performs a single
//! nanosecond synchronous read-lock snapshot of the precomputed sensitive `Authorization` header
//! (zero heap allocations) and POST verification inputs, then deserializes responses directly
//! from wire bytes into the target type without intermediate `serde_json::Value` trees.

use std::time::Duration;

use reqkit::{
    Bytes, HeaderValue, HttpError, HttpHook, HttpRequest, HttpResponse, Method, RequestInfo,
    ResponseInfo, StatusCode,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN, REFERER},
};
use serde::de::DeserializeOwned;

use crate::ClientError;
pub(crate) use crate::client::auth::PostVerificationMode;
use crate::client::session::AuthSnapshot;

/// Static `Origin` header value sent on POST requests.
const ORIGIN_VALUE: HeaderValue = HeaderValue::from_static("https://nepalstock.com");
/// Static `Accept: */*` value used for binary downloads (`css.wasm`, press-release attachments).
const ACCEPT_ANY: HeaderValue = HeaderValue::from_static("*/*");
/// Static `Content-Type: application/json` value for POST payloads.
const CONTENT_TYPE_JSON: HeaderValue = HeaderValue::from_static("application/json");

/// Lightweight [`reqkit::HttpHook`] emitting structured `tracing` events without allocations.
pub(crate) struct TracingHttpHook;

impl HttpHook for TracingHttpHook {
    fn on_request(&self, info: &RequestInfo<'_>) {
        tracing::trace!(
            method = %info.method,
            uri = %info.uri,
            body_len = info.body_len,
            attempt = info.attempt,
            "sending HTTPS request"
        );
    }

    fn on_response(&self, info: &ResponseInfo<'_>) {
        tracing::trace!(
            method = %info.method,
            uri = %info.uri,
            status = info.status.as_u16(),
            version = ?info.version,
            body_len = info.body_len,
            elapsed_ms = info.elapsed.as_millis(),
            attempt = info.attempt,
            "received HTTPS response"
        );
    }

    fn on_error(&self, info: &RequestInfo<'_>, err: &HttpError, elapsed: Duration) {
        tracing::debug!(
            method = %info.method,
            uri = %info.uri,
            error = %err,
            elapsed_ms = elapsed.as_millis(),
            attempt = info.attempt,
            "HTTPS request failed"
        );
    }
}

/// Resolves an optional relative `referer` path into an override [`HeaderValue`].
///
/// Returns `None` for `None` or `Some("/")` because `https://nepalstock.com/` is already installed
/// as a client-wide default header on the [`reqkit::HttpClient`]. Known static paths return static
/// zero-allocation [`HeaderValue`]s.
fn referer_override(referer: Option<&str>) -> Option<HeaderValue> {
    match referer {
        None | Some("/") => None,
        Some("/today-price") => Some(HeaderValue::from_static(
            "https://nepalstock.com/today-price",
        )),
        Some("/floor-sheet") => Some(HeaderValue::from_static(
            "https://nepalstock.com/floor-sheet",
        )),
        Some("/indices") => Some(HeaderValue::from_static("https://nepalstock.com/indices")),
        Some("/margin-trades") => Some(HeaderValue::from_static(
            "https://nepalstock.com/margin-trades",
        )),
        Some("/sector-summary") => Some(HeaderValue::from_static(
            "https://nepalstock.com/sector-summary",
        )),
        Some("/market-summary-history") => Some(HeaderValue::from_static(
            "https://nepalstock.com/market-summary-history",
        )),
        Some("/press-releases") => Some(HeaderValue::from_static(
            "https://nepalstock.com/press-releases",
        )),
        Some(path) => {
            let mut full = String::with_capacity("https://".len() + crate::client::HOST.len() + path.len());
            full.push_str("https://");
            full.push_str(crate::client::HOST);
            full.push_str(path);
            HeaderValue::from_str(&full).ok()
        }
    }
}

/// Checks in O(1) with zero allocations whether `body` is an empty JSON array (`[]`).
#[inline]
pub(crate) fn is_empty_json_array(body: &[u8]) -> bool {
    let trimmed = body.trim_ascii();
    trimmed
        .strip_prefix(b"[")
        .and_then(|rest| rest.strip_suffix(b"]"))
        .is_some_and(|inner| inner.trim_ascii().is_empty())
}

/// Parameters for a single request to the service.
#[derive(Clone)]
pub(crate) struct RequestOptions<'a> {
    /// Service-relative request path starting with `/`.
    pub(crate) path: &'a str,
    /// HTTP method for the request.
    pub(crate) method: Method,
    /// Optional relative path used to override the default `Referer` header.
    pub(crate) referer: Option<&'a str>,
    /// Optional pre-encoded JSON request body (also adds `Content-Type` and `Origin` headers).
    pub(crate) body: Option<Bytes>,
    /// Optional per-request timeout override passed directly to `reqkit`.
    pub(crate) timeout: Option<Duration>,
}

/// Formats a compact body preview (at most 200 Unicode characters from the first 512 bytes)
/// lazily on JSON decode failures.
pub(crate) fn error_body_preview(body: &[u8]) -> String {
    let sample = &body[..body.len().min(512)];
    String::from_utf8_lossy(sample)
        .trim()
        .chars()
        .take(200)
        .collect()
}

/// Deserializes a non-empty JSON [`HttpResponse`] directly into `T` in a single pass.
pub(crate) fn decode_json_response<T: DeserializeOwned>(
    response: &HttpResponse,
) -> Result<T, ClientError> {
    let body = response.bytes();
    if body.is_empty() {
        return Err(ClientError::EmptyResponseBody);
    }

    serde_json::from_slice(body).map_err(|error| {
        let content_type = response.content_type().unwrap_or("unknown");
        let preview = error_body_preview(body);
        HttpError::Json(format!(
            "non-JSON response: {error} (status={}, content_type={content_type}, body={preview})",
            response.status_u16()
        ))
        .into()
    })
}

/// Deserializes a JSON [`HttpResponse`] into `T`, returning `T::default()` when the server
/// replies with an empty JSON array `[]` instead of a page object.
fn decode_json_or_empty_array<T: DeserializeOwned + Default>(
    response: &HttpResponse,
) -> Result<T, ClientError> {
    let body = response.bytes();
    if body.is_empty() {
        return Err(ClientError::EmptyResponseBody);
    }
    if is_empty_json_array(body) {
        return Ok(T::default());
    }
    decode_json_response(response)
}

impl crate::Client {
    /// Sends one direct request using the currently cached access token and decodes JSON into `T`.
    ///
    /// Used inside `authenticate()` and `refresh()` while the caller already holds the
    /// authentication mutex.
    pub(crate) async fn request_json_direct<T: DeserializeOwned>(
        &self,
        options: RequestOptions<'_>,
    ) -> Result<T, ClientError> {
        let auth_header = self.read_session().auth_header();
        let response = self.send_with_auth(options, auth_header, true).await?;
        decode_json_response(&response)
    }

    /// Sends one request with a precomputed optional authorization header.
    async fn send_with_auth(
        &self,
        options: RequestOptions<'_>,
        auth_header: Option<HeaderValue>,
        decode_body: bool,
    ) -> Result<HttpResponse, ClientError> {
        let mut req = HttpRequest::new(options.method, options.path);

        if let Some(auth) = auth_header {
            req = req.header_typed(AUTHORIZATION, auth);
        }
        if let Some(referer) = referer_override(options.referer) {
            req = req.header_typed(REFERER, referer);
        }
        if !decode_body {
            req = req.header_typed(ACCEPT, ACCEPT_ANY);
        }
        if let Some(body) = options.body {
            req = req
                .header_typed(CONTENT_TYPE, CONTENT_TYPE_JSON)
                .header_typed(ORIGIN, ORIGIN_VALUE)
                .bytes(body);
        }
        if let Some(timeout) = options.timeout {
            req = req.timeout(timeout);
        }

        let response = if decode_body {
            self.inner.https.send(req).await?
        } else {
            self.inner.https.send_raw(req).await?
        };

        if response.status() == StatusCode::UNAUTHORIZED {
            return Err(ClientError::Unauthorized);
        }

        Ok(response.error_for_status()?)
    }

    /// Populates a fresh `{"id":<verification_code>}` JSON body directly from `snapshot`
    /// without touching the session lock again.
    fn apply_verification_body<'a>(
        options: &RequestOptions<'a>,
        snapshot: &AuthSnapshot,
        verification: Option<PostVerificationMode>,
    ) -> Result<RequestOptions<'a>, ClientError> {
        let Some(mode) = verification else {
            return Ok(options.clone());
        };

        let verification_code = Self::verification_code_from_snapshot(snapshot, mode)?;
        let mut resolved = options.clone();
        resolved.body = Some(Bytes::from(format!(r#"{{"id":{verification_code}}}"#)));
        Ok(resolved)
    }

    /// Sends an authenticated request and coordinates single-flight `401` token recovery.
    async fn request_response(
        &self,
        options: RequestOptions<'_>,
        decode_body: bool,
        verification: Option<PostVerificationMode>,
    ) -> Result<HttpResponse, ClientError> {
        let snapshot = self.authenticated_snapshot().await?;
        let attempt_options = Self::apply_verification_body(&options, &snapshot, verification)?;

        match self
            .send_with_auth(attempt_options, snapshot.auth_header.clone(), decode_body)
            .await
        {
            Ok(response) => Ok(response),
            Err(ClientError::Unauthorized) => {
                // Serialize only session recovery. Concurrent healthy requests never contend
                // on this mutex.
                let _auth_guard = self.inner.authentication_lock.lock().await;
                let current = self.read_session().snapshot();

                // Another concurrent task may have refreshed the token while we waited for the
                // mutex. Retry once with the newer token before starting another refresh.
                if current.auth_header.is_some()
                    && !AuthSnapshot::same_auth_header(&current.auth_header, &snapshot.auth_header)
                {
                    let retry_options =
                        Self::apply_verification_body(&options, &current, verification)?;
                    match self
                        .send_with_auth(retry_options, current.auth_header, decode_body)
                        .await
                    {
                        Ok(response) => return Ok(response),
                        Err(ClientError::Unauthorized) => {}
                        Err(error) => return Err(error),
                    }
                }

                match self.refresh(options.referer).await {
                    Ok(()) => {
                        let refreshed = self.read_session().snapshot();
                        let retry_options =
                            Self::apply_verification_body(&options, &refreshed, verification)?;
                        match self
                            .send_with_auth(retry_options, refreshed.auth_header, decode_body)
                            .await
                        {
                            Ok(response) => Ok(response),
                            Err(ClientError::Unauthorized) => {
                                self.clear_tokens_in_memory();
                                self.authenticate().await?;
                                let fresh = self.read_session().snapshot();
                                let retry_options =
                                    Self::apply_verification_body(&options, &fresh, verification)?;
                                self.send_with_auth(retry_options, fresh.auth_header, decode_body)
                                    .await
                            }
                            Err(error) => Err(error),
                        }
                    }
                    Err(_) => {
                        self.clear_tokens_in_memory();
                        self.authenticate().await?;
                        let fresh = self.read_session().snapshot();
                        let retry_options =
                            Self::apply_verification_body(&options, &fresh, verification)?;
                        self.send_with_auth(retry_options, fresh.auth_header, decode_body)
                            .await
                    }
                }
            }
            Err(error) => Err(error),
        }
    }

    /// Sends an authenticated GET request and deserializes its JSON response directly into `T`.
    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        referer: Option<&str>,
    ) -> Result<T, ClientError> {
        let response = self
            .request_response(
                RequestOptions {
                    method: Method::GET,
                    path,
                    body: None,
                    referer,
                    timeout: None,
                },
                true,
                None,
            )
            .await?;
        decode_json_response(&response)
    }

    /// Sends an authenticated GET request with an optional timeout, mapping empty JSON arrays
    /// `[]` to `T::default()` without intermediate `serde_json::Value` allocation.
    pub(crate) async fn get_or_empty_array<T: DeserializeOwned + Default>(
        &self,
        path: &str,
        referer: Option<&str>,
        timeout: Option<Duration>,
    ) -> Result<T, ClientError> {
        let response = self
            .request_response(
                RequestOptions {
                    method: Method::GET,
                    path,
                    body: None,
                    referer,
                    timeout,
                },
                true,
                None,
            )
            .await?;
        decode_json_or_empty_array(&response)
    }

    /// Sends a JSON POST request carrying a fresh verification `{"id":...}` body and deserializes
    /// the response directly into `T`.
    pub(crate) async fn post_verified<T: DeserializeOwned>(
        &self,
        path: &str,
        referer: Option<&str>,
        mode: PostVerificationMode,
    ) -> Result<T, ClientError> {
        self.post_verified_with_timeout(path, referer, mode, None)
            .await
    }

    /// Sends a verified POST request with an optional per-request timeout override.
    pub(crate) async fn post_verified_with_timeout<T: DeserializeOwned>(
        &self,
        path: &str,
        referer: Option<&str>,
        mode: PostVerificationMode,
        timeout: Option<Duration>,
    ) -> Result<T, ClientError> {
        let response = self
            .request_response(
                RequestOptions {
                    method: Method::POST,
                    path,
                    body: None,
                    referer,
                    timeout,
                },
                true,
                Some(mode),
            )
            .await?;
        decode_json_response(&response)
    }

    /// Sends a verified POST request, mapping empty JSON arrays `[]` to `T::default()` without
    /// intermediate `serde_json::Value` allocation.
    pub(crate) async fn post_verified_or_empty_array<T: DeserializeOwned + Default>(
        &self,
        path: &str,
        referer: Option<&str>,
        mode: PostVerificationMode,
        timeout: Option<Duration>,
    ) -> Result<T, ClientError> {
        let response = self
            .request_response(
                RequestOptions {
                    method: Method::POST,
                    path,
                    body: None,
                    referer,
                    timeout,
                },
                true,
                Some(mode),
            )
            .await?;
        decode_json_or_empty_array(&response)
    }

    /// Downloads the raw undecoded response body as bytes.
    pub(crate) async fn bytes(
        &self,
        path: &str,
        referer: Option<&str>,
    ) -> Result<Vec<u8>, ClientError> {
        let response = self
            .request_response(
                RequestOptions {
                    method: Method::GET,
                    path,
                    body: None,
                    referer,
                    timeout: None,
                },
                false,
                None,
            )
            .await?;
        Ok(response.into_bytes().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_json_array_detection_handles_whitespace_and_non_empty() {
        assert!(is_empty_json_array(b"[]"));
        assert!(is_empty_json_array(b"  [ \n\t ] "));
        assert!(!is_empty_json_array(b"[1]"));
        assert!(!is_empty_json_array(b"{}"));
        assert!(!is_empty_json_array(b""));
    }

    #[test]
    fn referer_override_uses_static_values_for_known_paths() {
        assert!(referer_override(None).is_none());
        assert!(referer_override(Some("/")).is_none());
        assert_eq!(
            referer_override(Some("/floor-sheet"))
                .unwrap()
                .to_str()
                .unwrap(),
            "https://nepalstock.com/floor-sheet"
        );
        assert_eq!(
            referer_override(Some("/marketdepth/131"))
                .unwrap()
                .to_str()
                .unwrap(),
            "https://nepalstock.com/marketdepth/131"
        );
    }
}
