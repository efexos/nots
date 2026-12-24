//! Authentication proof, token handling, and session refresh operations.
//!
//! All state-changing authentication paths run under the client's shared authentication
//! mutex. The proof request and ordinary authenticated requests can use the HTTPS client
//! concurrently, while token state is committed under a short write lock after both
//! reconstructed tokens are available. Token reconstruction itself runs on Tokio's
//! blocking pool because Wasmi's store cannot safely be moved between threads.

mod wasm;

use crate::models::auth;
use wasm::Wasm;

pub use wasm::WasmError;

/// Selects the salt-index branch used when computing POST body verification codes.
#[derive(Clone, Copy)]
pub(crate) enum PostVerificationMode {
    /// Standard data POSTs (`today-price`, `floorsheet`): `code % 10 < 5 ? 1 : 3`.
    Standard,
    /// Graph data POSTs (`/api/nots/graph/index/{id}`): `code % 10 < 5 ? 3 : 1`.
    Graph,
}

/// Lookup table indexed by `market-open.id` when computing POST verification codes.
const POST_CODE_SEEDS: [i32; 100] = [
    147, 117, 239, 143, 157, 312, 161, 612, 512, 804, 411, 527, 170, 511, 421, 667, 764, 621, 301,
    106, 133, 793, 411, 511, 312, 423, 344, 346, 653, 758, 342, 222, 236, 811, 711, 611, 122, 447,
    128, 199, 183, 135, 489, 703, 800, 745, 152, 863, 134, 211, 142, 564, 375, 793, 212, 153, 138,
    153, 648, 611, 151, 649, 318, 143, 117, 756, 119, 141, 717, 113, 112, 146, 162, 660, 693, 261,
    362, 354, 251, 641, 157, 178, 631, 192, 734, 445, 192, 883, 187, 122, 591, 731, 852, 384, 565,
    596, 451, 772, 624, 691,
];

/// Inputs for reconstructing either an access token or a refresh token via Wasm.
struct TokenOptions<'a> {
    /// Raw scrambled token string returned by the server.
    token: &'a str,
    /// Five integer salts returned alongside the token.
    salts: [i32; 5],
    /// Selects the refresh-token salt permutation when `true`.
    is_refresh_token: bool,
}

/// Validates a Wasm export index is non-negative before converting to `usize`.
fn wasm_index(name: &str, value: i32) -> Result<usize, WasmError> {
    usize::try_from(value).map_err(|_| WasmError::Function {
        function: name.to_owned(),
        message: format!("returned negative index: {value}"),
    })
}

/// Computes a POST body verification `id` from the seed index, day of month, and proof salts.
fn compute_post_verification_code(
    seed_index: usize,
    day: i32,
    proof_salts: [i32; 5],
    mode: PostVerificationMode,
) -> Result<i32, crate::ClientError> {
    let seed =
        *POST_CODE_SEEDS
            .get(seed_index)
            .ok_or(crate::ClientError::InvalidVerificationSeed(
                seed_index as i64,
            ))?;
    let code = seed + seed_index as i32 + 2 * day;
    let index = match mode {
        PostVerificationMode::Standard => {
            if code % 10 < 5 {
                1
            } else {
                3
            }
        }
        PostVerificationMode::Graph => {
            if code % 10 < 5 {
                3
            } else {
                1
            }
        }
    };
    Ok(code + proof_salts[index] * day - proof_salts[index - 1])
}

impl crate::Client {
    /// Requests the server challenge used to establish an authenticated session.
    ///
    /// Transient transport and non-success HTTP responses are retried up to three times,
    /// with a short delay between attempts. An explicit `401` is returned immediately.
    async fn proof(&self) -> Result<auth::AuthResponse, crate::ClientError> {
        let mut last_error = None;

        let headers = self
            .build_headers(crate::client::transport::HeaderOptions {
                accept: "application/json, text/plain, */*",
                referer: None,
                extra_headers: &[],
            })
            .await;

        for attempt in 1..=3 {
            let req = reqkit::HttpRequest {
                method: reqkit::Method::GET,
                path: "/api/authenticate/prove",
                headers: headers.clone(),
                body: reqkit::Bytes::new(),
            };
            match self.https.send_bytes_decoded(req).await {
                Ok((status, resp_headers, body)) => {
                    if status == 401 {
                        return Err(crate::ClientError::Unauthorized);
                    }
                    if !(200..300).contains(&status) {
                        last_error = Some(crate::ClientError::HttpError(
                            reqkit::HttpError::Status(status),
                        ));
                    } else {
                        let content_type = resp_headers
                            .get(reqkit::header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("unknown");
                        let preview = String::from_utf8_lossy(&body)
                            .trim()
                            .chars()
                            .take(200)
                            .collect::<String>();
                        return serde_json::from_slice::<auth::AuthResponse>(&body).map_err(|e| {
                            crate::ClientError::HttpError(reqkit::HttpError::Json(format!(
                                "Auth proof JSON parsing failed: {} \
                                 (status={}, content_type={}, body={})",
                                e, status, content_type, preview,
                            )))
                        });
                    }
                }
                Err(e) => {
                    last_error = Some(crate::ClientError::HttpError(e));
                }
            }
            if attempt < 3 {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            }
        }
        Err(last_error.expect("At least one attempt was made"))
    }

    /// Rebuilds one token by asking the server's WebAssembly exports for five indices.
    ///
    /// Each export receives its own server-defined ordering of the five salts. The returned
    /// indices partition the token into contiguous character ranges, which are appended in
    /// their existing order below. The separate ordering for refresh tokens mirrors the
    /// server protocol and must remain unchanged.
    fn token(wasm: &mut Wasm, options: TokenOptions<'_>) -> Result<String, WasmError> {
        let (cdx_args, rdx_args, bdx_args, ndx_args, mdx_args) = if options.is_refresh_token {
            (
                [
                    options.salts[1],
                    options.salts[0],
                    options.salts[2],
                    options.salts[4],
                    options.salts[3],
                ],
                [
                    options.salts[1],
                    options.salts[0],
                    options.salts[2],
                    options.salts[3],
                    options.salts[4],
                ],
                [
                    options.salts[1],
                    options.salts[0],
                    options.salts[3],
                    options.salts[2],
                    options.salts[4],
                ],
                [
                    options.salts[1],
                    options.salts[0],
                    options.salts[3],
                    options.salts[2],
                    options.salts[4],
                ],
                [
                    options.salts[1],
                    options.salts[0],
                    options.salts[3],
                    options.salts[2],
                    options.salts[4],
                ],
            )
        } else {
            (
                [
                    options.salts[0],
                    options.salts[1],
                    options.salts[2],
                    options.salts[3],
                    options.salts[4],
                ],
                [
                    options.salts[0],
                    options.salts[1],
                    options.salts[3],
                    options.salts[2],
                    options.salts[4],
                ],
                [
                    options.salts[0],
                    options.salts[1],
                    options.salts[3],
                    options.salts[2],
                    options.salts[4],
                ],
                [
                    options.salts[0],
                    options.salts[1],
                    options.salts[3],
                    options.salts[2],
                    options.salts[4],
                ],
                [
                    options.salts[0],
                    options.salts[1],
                    options.salts[3],
                    options.salts[2],
                    options.salts[4],
                ],
            )
        };

        let cdx = wasm_index("cdx", wasm.call("cdx", cdx_args)?)?;
        let rdx = wasm_index("rdx", wasm.call("rdx", rdx_args)?)?;
        let bdx = wasm_index("bdx", wasm.call("bdx", bdx_args)?)?;
        let ndx = wasm_index("ndx", wasm.call("ndx", ndx_args)?)?;
        let mdx = wasm_index("mdx", wasm.call("mdx", mdx_args)?)?;

        let chars: Vec<char> = options.token.chars().collect();
        let mut result = String::new();

        for &ch in chars.iter().take(cdx.min(chars.len())) {
            result.push(ch);
        }
        for &ch in chars
            .iter()
            .take(rdx.min(chars.len()))
            .skip(cdx.saturating_add(1))
        {
            result.push(ch);
        }
        for &ch in chars
            .iter()
            .take(bdx.min(chars.len()))
            .skip(rdx.saturating_add(1))
        {
            result.push(ch);
        }
        for &ch in chars
            .iter()
            .take(ndx.min(chars.len()))
            .skip(bdx.saturating_add(1))
        {
            result.push(ch);
        }
        for &ch in chars
            .iter()
            .take(mdx.min(chars.len()))
            .skip(ndx.saturating_add(1))
        {
            result.push(ch);
        }
        for &ch in chars.iter().skip(mdx.saturating_add(1)) {
            result.push(ch);
        }

        Ok(result)
    }

    /// Reconstructs both response tokens on Tokio's blocking pool.
    ///
    /// Wasmi's store is intentionally thread-affine and therefore is created and used
    /// entirely inside the blocking task rather than being stored in the shareable client.
    async fn tokens(
        &self,
        response: &auth::AuthResponse,
    ) -> Result<(String, String), crate::ClientError> {
        let wasm_bytes = self.wasm_bytes().await?;
        let access_token = response.access_token.clone();
        let refresh_token = response.refresh_token.clone();
        let salts = [
            response.salt1,
            response.salt2,
            response.salt3,
            response.salt4,
            response.salt5,
        ];

        let tokens = tokio::task::spawn_blocking(move || {
            let mut wasm = Wasm::new();
            wasm.init(&wasm_bytes)?;
            let access_token = Self::token(
                &mut wasm,
                TokenOptions {
                    token: &access_token,
                    salts,
                    is_refresh_token: false,
                },
            )?;
            let refresh_token = Self::token(
                &mut wasm,
                TokenOptions {
                    token: &refresh_token,
                    salts,
                    is_refresh_token: true,
                },
            )?;
            Ok::<_, WasmError>((access_token, refresh_token))
        })
        .await
        .map_err(|error| {
            crate::ClientError::Wasm(WasmError::Function {
                function: "wasm worker".to_owned(),
                message: error.to_string(),
            })
        })??;

        Ok(tokens)
    }

    /// Updates in-memory authentication state from a server response.
    async fn save(&self, res: auth::AuthResponse, is_auth: bool) -> Result<(), crate::ClientError> {
        let salts = [res.salt1, res.salt2, res.salt3, res.salt4, res.salt5];
        let (access_token, refresh_token) = self.tokens(&res).await?;

        let mut state = self.session.write().await;
        state.access_token = access_token;
        state.refresh_token = refresh_token;
        state.salts = salts;

        if is_auth {
            state.proof_salts = salts;
        }

        state.timestamp = res.server_time;
        state.is_display_active = res.is_display_active;
        state.popup_doc_for = res.popup_doc_for;

        Ok(())
    }

    /// Performs the initial authentication flow and persists the resulting state.
    ///
    /// The order is significant: ensure the WebAssembly module is available, obtain the
    /// proof response, reconstruct both tokens, request the market status used by the
    /// existing initialization flow, and finally persist the updated state.
    pub(crate) async fn authenticate(&self) -> Result<(), crate::ClientError> {
        self.wasm_bytes().await?;

        let proof = self.proof().await?;
        self.save(proof, true).await?;

        let v = self
            .request_json(crate::client::transport::RequestOptions {
                method: reqkit::Method::GET,
                path: "/api/nots/nepse-data/market-open",
                body: None,
                referer: None,
            })
            .await?;

        let market: crate::models::market::MarketOpen = serde_json::from_value(v)?;
        let seed_index = usize::try_from(market.id)
            .ok()
            .filter(|&idx| idx < POST_CODE_SEEDS.len())
            .ok_or(crate::ClientError::InvalidVerificationSeed(market.id))?;
        let state = {
            let mut state = self.session.write().await;
            state.verification_seed_index = seed_index;
            state.clone()
        };
        self.persist.save(&state)?;

        Ok(())
    }

    /// Refreshes the current session with its stored refresh token.
    ///
    /// Callers coordinate this operation through the shared authentication lock. The response tokens are
    /// computed before updating shared state, then the resulting state snapshot is saved.
    pub(crate) async fn refresh(&self, referer: Option<&str>) -> Result<(), crate::ClientError> {
        let refresh_token = self.session.read().await.refresh_token.clone();
        if refresh_token.is_empty() {
            return Err(crate::ClientError::MissingRefreshToken);
        }
        self.wasm_bytes().await?;

        let v = self
            .request_json(crate::client::transport::RequestOptions {
                method: reqkit::Method::POST,
                path: "/api/authenticate/refresh-token",
                body: Some(serde_json::json!({"refreshToken": refresh_token}).to_string()),
                referer,
            })
            .await?;

        let auth_resp: crate::models::auth::AuthResponse = serde_json::from_value(v)?;
        self.save(auth_resp, false).await?;
        let state = self.session.read().await.clone();
        self.persist.save(&state)?;
        Ok(())
    }

    /// Computes the verification value required by the data-query POST endpoints.
    ///
    /// Combines the current local day of the month, `POST_CODE_SEEDS[verification_seed_index]`,
    /// and a salt pair from `proof_salts` to match the server's expected payload `id`.
    pub(crate) async fn post_verification_code(
        &self,
        mode: PostVerificationMode,
    ) -> Result<i32, crate::ClientError> {
        let day = i32::from(crate::client::date::CivilDate::today_local().day());
        let session = self.session.read().await;
        compute_post_verification_code(
            session.verification_seed_index,
            day,
            session.proof_salts,
            mode,
        )
    }

    /// Ensures the client has an access token, running initial authentication once when needed.
    ///
    /// The fast path only reads the current token. If it is absent, callers serialize on
    /// the authentication mutex and check again after acquiring it, ensuring concurrent
    /// initial requests do not each run the full authentication flow.
    pub(crate) async fn ensure_authenticated(&self) -> Result<(), crate::ClientError> {
        if !self.session.read().await.access_token.is_empty() {
            return Ok(());
        }

        let _auth_guard = self.authentication_lock.lock().await;
        if self.session.read().await.access_token.is_empty() {
            self.authenticate().await?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_verification_code_branches_standard_and_graph() {
        // seed_index = 0 -> POST_CODE_SEEDS[0] = 147, day = 1 -> code = 149 (149 % 10 = 9 >= 5)
        // Standard: index = 3, Graph: index = 1
        let salts = [10, 25, 30, 70, 50];
        let standard = compute_post_verification_code(0, 1, salts, PostVerificationMode::Standard)
            .expect("valid seed");
        let graph = compute_post_verification_code(0, 1, salts, PostVerificationMode::Graph)
            .expect("valid seed");
        assert_eq!(standard, 149 + 70 - 30);
        assert_eq!(graph, 149 + 25 - 10);

        // seed_index = 1 -> POST_CODE_SEEDS[1] = 117, day = 1 -> code = 120 (120 % 10 = 0 < 5)
        let standard_lt5 =
            compute_post_verification_code(1, 1, salts, PostVerificationMode::Standard)
                .expect("valid seed");
        let graph_lt5 = compute_post_verification_code(1, 1, salts, PostVerificationMode::Graph)
            .expect("valid seed");
        assert_eq!(standard_lt5, 120 + 25 - 10);
        assert_eq!(graph_lt5, 120 + 70 - 30);
    }

    #[test]
    fn post_verification_code_rejects_out_of_range_seed() {
        let err = compute_post_verification_code(
            POST_CODE_SEEDS.len(),
            1,
            [1, 2, 3, 4, 5],
            PostVerificationMode::Standard,
        )
        .expect_err("out-of-range seed should error");
        assert!(matches!(
            err,
            crate::ClientError::InvalidVerificationSeed(_)
        ));
    }
}
