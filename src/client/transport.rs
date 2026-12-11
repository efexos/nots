//! HTTP request construction, authentication, and response decoding.
//!
//! This module snapshots credentials before sending a request and never holds the state
//! lock across network I/O. Normal requests can therefore overlap. The authentication
//! mutex is acquired only for lazy initial authentication and `401` recovery; requests
//! whose credentials were refreshed by another task reuse the new token instead of
//! starting another refresh flow.

use reqkit::{
    HeaderMap, HeaderName, HeaderValue, Method,
    header::{
        ACCEPT, ACCEPT_ENCODING, ACCEPT_LANGUAGE, CONTENT_LENGTH, CONTENT_TYPE, HOST, ORIGIN,
        REFERER, USER_AGENT,
    },
};
use serde::de::DeserializeOwned;
use serde_json::{Value, from_slice};

use crate::ClientError;

/// Values used to construct the headers for a service request.
pub(crate) struct HeaderOptions<'a> {
    /// Value for the `Accept` header.
    pub(crate) accept: &'a str,
    /// Optional relative path appended to `https://{HOST}` for the `Referer` header.
    pub(crate) referer: Option<&'a str>,
    /// Additional header name/value pairs inserted after the defaults.
    pub(crate) extra_headers: &'a [(String, String)],
}

/// Parameters for a single request to the service.
#[derive(Clone)]
pub(crate) struct RequestOptions<'a> {
    /// Service-relative request path starting with `/`.
    pub(crate) path: &'a str,
    /// HTTP method for the request.
    pub(crate) method: Method,
    /// Optional relative path used for the `Referer` header.
    pub(crate) referer: Option<&'a str>,
    /// Optional JSON request body string (also adds `Content-Type` and `Origin` headers).
    pub(crate) body: Option<String>,
}

impl crate::Client {
    /// Builds the default service headers and adds valid caller-supplied headers.
    pub(crate) async fn build_headers(&self, options: HeaderOptions<'_>) -> reqkit::HeaderMap {
        let agent = self.session.read().await.agent.clone();
        let mut headers = HeaderMap::new();

        headers.insert(ACCEPT, options.accept.parse().unwrap());
        headers.insert(ACCEPT_ENCODING, "gzip".parse().unwrap());
        headers.insert(
            ACCEPT_LANGUAGE,
            "en-GB,en-US;q=0.9,en;q=0.8".parse().unwrap(),
        );
        headers.insert(HOST, crate::client::HOST.parse().unwrap());
        headers.insert(
            REFERER,
            match options.referer {
                Some(r) => format!("https://{}{}", crate::client::HOST, r),
                None => format!("https://{}/", crate::client::HOST),
            }
            .parse()
            .unwrap(),
        );
        headers.insert(USER_AGENT, agent.parse().unwrap());

        for (k, v) in options.extra_headers {
            if let (Ok(name), Ok(val)) = (k.parse::<HeaderName>(), v.parse::<HeaderValue>()) {
                headers.insert(name, val);
            }
        }

        headers
    }

    /// Sends one authenticated request and decodes a successful, non-empty JSON response.
    pub(crate) async fn request_json(
        &self,
        options: RequestOptions<'_>,
    ) -> Result<Value, ClientError> {
        let access_token = self.session.read().await.access_token.clone();
        let (status, headers, body) = self.send_with_token(options, &access_token, true).await?;
        Self::decode_json_response(status, &headers, &body)
    }

    /// Sends a request with a token snapshot, optionally decoding compressed response bytes.
    async fn send_with_token(
        &self,
        options: RequestOptions<'_>,
        access_token: &str,
        decode_body: bool,
    ) -> Result<(u16, HeaderMap, reqkit::Bytes), ClientError> {
        let mut extras: Vec<(String, String)> = Vec::new();
        if !access_token.is_empty() {
            extras.push((
                "Authorization".to_string(),
                format!("Salter {access_token}"),
            ));
        }

        let mut headers = self
            .build_headers(HeaderOptions {
                accept: if decode_body {
                    "application/json, text/plain, */*"
                } else {
                    "*/*"
                },
                referer: options.referer,
                extra_headers: &extras,
            })
            .await;

        let body = match &options.body {
            Some(body) => {
                headers.insert(CONTENT_TYPE, "application/json".parse().unwrap());
                headers.insert(CONTENT_LENGTH, body.len().to_string().parse().unwrap());
                headers.insert(
                    ORIGIN,
                    format!("https://{}", crate::client::HOST).parse().unwrap(),
                );
                reqkit::Bytes::from(body.clone())
            }
            None => reqkit::Bytes::new(),
        };
        let request = reqkit::HttpRequest {
            method: options.method,
            path: options.path,
            headers,
            body,
        };

        let (status, response_headers, response_body) = if decode_body {
            self.https.send_bytes_decoded(request).await?
        } else {
            self.https.send(request).await?
        };

        if status == 401 {
            return Err(ClientError::Unauthorized);
        }
        if !(200..300).contains(&status) {
            return Err(ClientError::HttpError(reqkit::HttpError::Status(status)));
        }

        Ok((status, response_headers, response_body))
    }

    /// Parses a non-empty JSON response while preserving useful context on decode errors.
    fn decode_json_response(
        status: u16,
        response_headers: &HeaderMap,
        body: &[u8],
    ) -> Result<Value, ClientError> {
        if body.is_empty() {
            return Err(ClientError::EmptyResponseBody);
        }

        let content_type = response_headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("unknown");
        let preview = String::from_utf8_lossy(body)
            .trim()
            .chars()
            .take(200)
            .collect::<String>();

        from_slice(body).map_err(|error| {
            reqkit::HttpError::Json(format!(
                "non-JSON response: {error} (status={status}, content_type={content_type}, body={preview})"
            ))
            .into()
        })
    }

    /// Sends an authenticated request and coordinates refresh when credentials are rejected.
    async fn request_response(
        &self,
        options: RequestOptions<'_>,
        decode_body: bool,
    ) -> Result<(u16, HeaderMap, reqkit::Bytes), ClientError> {
        self.ensure_authenticated().await?;
        let access_token = self.session.read().await.access_token.clone();

        match self
            .send_with_token(options.clone(), &access_token, decode_body)
            .await
        {
            Ok(response) => Ok(response),
            Err(ClientError::Unauthorized) => {
                // Serialize only session recovery. Successful independent requests do not
                // hold this lock and remain free to run at the same time.
                let _auth_guard = self.authentication_lock.lock().await;
                let current_token = self.session.read().await.access_token.clone();

                // A request that started with an expired token may finish after another
                // request has already refreshed it. Retry once with the newer token first.
                if current_token != access_token {
                    match self
                        .send_with_token(options.clone(), &current_token, decode_body)
                        .await
                    {
                        Ok(response) => return Ok(response),
                        Err(ClientError::Unauthorized) => {}
                        Err(error) => return Err(error),
                    }
                }

                match self.refresh(options.referer).await {
                    Ok(()) => match self
                        .send_with_token(
                            options.clone(),
                            &self.session.read().await.access_token.clone(),
                            decode_body,
                        )
                        .await
                    {
                        Ok(response) => Ok(response),
                        Err(ClientError::Unauthorized) => {
                            self.clear_tokens().await;
                            self.authenticate().await?;
                            let token = self.session.read().await.access_token.clone();
                            self.send_with_token(options, &token, decode_body).await
                        }
                        Err(error) => Err(error),
                    },
                    Err(_) => {
                        self.clear_tokens().await;
                        self.authenticate().await?;
                        let token = self.session.read().await.access_token.clone();
                        self.send_with_token(options, &token, decode_body).await
                    }
                }
            }
            Err(error) => Err(error),
        }
    }

    /// Sends a JSON request and returns the decoded value.
    async fn request(&self, options: RequestOptions<'_>) -> Result<Value, ClientError> {
        let (status, headers, body) = self.request_response(options, true).await?;
        Self::decode_json_response(status, &headers, &body)
    }

    /// Clears tokens after refresh failure so the next authentication flow starts fresh.
    async fn clear_tokens(&self) {
        let mut state = self.session.write().await;
        state.access_token.clear();
        state.refresh_token.clear();
    }

    /// Sends an authenticated GET request and deserializes its JSON response.
    ///
    /// `path` must be a service-relative path beginning with `/`. The response must be a
    /// successful, non-empty JSON body; transport, authorization, empty-body, and JSON
    /// decoding failures are returned as [`ClientError`].
    ///
    /// This method borrows the client immutably, so independent calls may be polled at the
    /// same time. Authentication recovery is coordinated internally.
    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        referer: Option<&str>,
    ) -> Result<T, ClientError> {
        let v = self
            .request(RequestOptions {
                method: Method::GET,
                path,
                body: None,
                referer,
            })
            .await?;
        Ok(serde_json::from_value(v)?)
    }

    /// Sends a JSON POST request and deserializes the response.
    ///
    /// Callers should restrict paths to known read-only data endpoints.
    pub(crate) async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &Value,
        referer: Option<&str>,
    ) -> Result<T, ClientError> {
        let value = self
            .request(RequestOptions {
                method: Method::POST,
                path,
                body: Some(body.to_string()),
                referer,
            })
            .await?;
        Ok(serde_json::from_value(value)?)
    }

    /// Downloads the response body as bytes without JSON parsing or content decoding.
    pub(crate) async fn bytes(
        &self,
        path: &str,
        referer: Option<&str>,
    ) -> Result<Vec<u8>, ClientError> {
        let (_, _, body) = self
            .request_response(
                RequestOptions {
                    method: Method::GET,
                    path,
                    body: None,
                    referer,
                },
                false,
            )
            .await?;
        Ok(body.to_vec())
    }
}
