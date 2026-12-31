//! Authentication proof, token reconstruction, and session refresh operations.
//!
//! All state-changing authentication paths run under the client's shared authentication
//! mutex. Initial authentication overlaps downloading/compiling `css.wasm` with the
//! `/api/authenticate/prove` challenge request via `tokio::try_join!`, and refresh overlaps
//! lazy Wasm compilation with `/api/authenticate/refresh-token`. Reconstructed tokens are
//! stored in zeroized [`keycrypt::SecretString`] containers and persisted asynchronously via
//! `persistx` + `keycrypt` without blocking Tokio worker threads.

mod wasm;

use std::time::Duration;

use keycrypt::SecretString;
use reqkit::{Bytes, Method, StatusCode};
use serde::Serialize;

use crate::client::session::{AuthSnapshot, AuthUpdate};
use crate::client::transport::{RequestOptions, decode_json_response};
use crate::models::auth;
pub(crate) use wasm::CompiledWasm;
use wasm::WasmInstance;

pub use wasm::WasmError;

/// Maximum retry attempts for `/api/authenticate/prove`.
const PROOF_ATTEMPTS: u8 = 3;
/// Base retry delay for `/api/authenticate/prove`.
const PROOF_RETRY_DELAY: Duration = Duration::from_millis(300);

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

/// Borrowed payload serialized directly for `/api/authenticate/refresh-token` without `serde_json::Value`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RefreshTokenRequest<'a> {
    refresh_token: &'a str,
}

/// Validates a Wasm export index is non-negative before converting to `usize`.
fn wasm_index(name: &str, value: i32) -> Result<usize, WasmError> {
    usize::try_from(value).map_err(|_| WasmError::Function {
        function: name.to_owned(),
        message: format!("returned negative index: {value}"),
    })
}

/// Slices a scrambled token string by the five cut indices `[cdx, rdx, bdx, ndx, mdx]`.
///
/// Uses direct zero-allocation byte slicing for ASCII tokens (all JWTs) and falls back to
/// Unicode scalar indexing for non-ASCII inputs while preserving exact boundary semantics.
fn reconstruct_token_from_indices(token: &str, cuts: [usize; 5]) -> SecretString {
    let [cdx, rdx, bdx, ndx, mdx] = cuts;

    if token.is_ascii() {
        let len = token.len();
        let mut result = String::with_capacity(len);
        let ranges = [
            (0, cdx.min(len)),
            (cdx.saturating_add(1), rdx.min(len)),
            (rdx.saturating_add(1), bdx.min(len)),
            (bdx.saturating_add(1), ndx.min(len)),
            (ndx.saturating_add(1), mdx.min(len)),
            (mdx.saturating_add(1), len),
        ];
        for (start, end) in ranges {
            if start < end {
                result.push_str(&token[start..end]);
            }
        }
        return SecretString::new(result);
    }

    let chars: Vec<char> = token.chars().collect();
    let len = chars.len();
    let mut result = String::with_capacity(token.len());
    let ranges = [
        (0, cdx.min(len)),
        (cdx.saturating_add(1), rdx.min(len)),
        (rdx.saturating_add(1), bdx.min(len)),
        (bdx.saturating_add(1), ndx.min(len)),
        (ndx.saturating_add(1), mdx.min(len)),
        (mdx.saturating_add(1), len),
    ];
    for (start, end) in ranges {
        if start < end {
            for &ch in &chars[start..end] {
                result.push(ch);
            }
        }
    }
    SecretString::new(result)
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
    /// honoring `Retry-After` headers when present. An explicit `401` is returned immediately.
    async fn proof(&self) -> Result<auth::AuthResponse, crate::ClientError> {
        let mut last_error = None;

        for attempt in 1..=PROOF_ATTEMPTS {
            match self.inner.https.get("/api/authenticate/prove").send().await {
                Ok(response) => {
                    if response.status() == StatusCode::UNAUTHORIZED {
                        return Err(crate::ClientError::Unauthorized);
                    }
                    if !response.is_success() {
                        let retry_after = response.retry_after();
                        let err = response
                            .error_for_status()
                            .expect_err("non-2xx status must error");
                        last_error = Some(crate::ClientError::HttpError(err));
                        if attempt < PROOF_ATTEMPTS {
                            let delay = retry_after
                                .unwrap_or(PROOF_RETRY_DELAY)
                                .min(Duration::from_secs(5));
                            tokio::time::sleep(delay).await;
                        }
                    } else {
                        return decode_json_response(&response);
                    }
                }
                Err(err) => {
                    let delay = err
                        .retry_after()
                        .unwrap_or(PROOF_RETRY_DELAY)
                        .min(Duration::from_secs(5));
                    last_error = Some(crate::ClientError::HttpError(err));
                    if attempt < PROOF_ATTEMPTS {
                        tokio::time::sleep(delay).await;
                    }
                }
            }
        }

        Err(last_error.expect("at least one attempt was made"))
    }

    /// Rebuilds one token by invoking the five exported Wasm salt functions.
    fn token(wasm: &mut WasmInstance, options: TokenOptions<'_>) -> Result<SecretString, WasmError> {
        let s = options.salts;
        let (cdx_args, rdx_args, bdx_args, ndx_args, mdx_args) = if options.is_refresh_token {
            (
                [s[1], s[0], s[2], s[4], s[3]],
                [s[1], s[0], s[2], s[3], s[4]],
                [s[1], s[0], s[3], s[2], s[4]],
                [s[1], s[0], s[3], s[2], s[4]],
                [s[1], s[0], s[3], s[2], s[4]],
            )
        } else {
            (
                [s[0], s[1], s[2], s[3], s[4]],
                [s[0], s[1], s[3], s[2], s[4]],
                [s[0], s[1], s[3], s[2], s[4]],
                [s[0], s[1], s[3], s[2], s[4]],
                [s[0], s[1], s[3], s[2], s[4]],
            )
        };

        let cuts = [
            wasm_index("cdx", wasm.call("cdx", cdx_args)?)?,
            wasm_index("rdx", wasm.call("rdx", rdx_args)?)?,
            wasm_index("bdx", wasm.call("bdx", bdx_args)?)?,
            wasm_index("ndx", wasm.call("ndx", ndx_args)?)?,
            wasm_index("mdx", wasm.call("mdx", mdx_args)?)?,
        ];

        Ok(reconstruct_token_from_indices(options.token, cuts))
    }

    /// Reconstructs both response tokens on Tokio's blocking pool using the precompiled Wasm module.
    async fn tokens(
        compiled: CompiledWasm,
        response: &auth::AuthResponse,
    ) -> Result<(SecretString, SecretString), crate::ClientError> {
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
            let mut wasm = compiled.instantiate()?;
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
    async fn commit_auth_response(
        &self,
        compiled: CompiledWasm,
        res: auth::AuthResponse,
        is_initial_auth: bool,
    ) -> Result<(), crate::ClientError> {
        let salts = [res.salt1, res.salt2, res.salt3, res.salt4, res.salt5];
        let (access_token, refresh_token) = Self::tokens(compiled, &res).await?;

        self.write_session().update_auth(AuthUpdate {
            access_token,
            refresh_token,
            salts,
            is_initial_auth,
            timestamp: res.server_time,
            is_display_active: res.is_display_active,
            popup_doc_for: res.popup_doc_for,
        });

        Ok(())
    }

    /// Performs the initial authentication flow and persists the resulting encrypted state.
    ///
    /// Downloads/compiles `css.wasm` and fetches `/api/authenticate/prove` concurrently via
    /// [`crate::client::try_join2`] to eliminate one full network round-trip on cold start.
    pub(crate) async fn authenticate(&self) -> Result<(), crate::ClientError> {
        let (compiled, proof) =
            crate::client::try_join2(self.compiled_wasm(), self.proof()).await?;
        self.commit_auth_response(compiled, proof, true).await?;

        let market: crate::models::market::MarketOpen = self
            .request_json_direct(RequestOptions {
                method: Method::GET,
                path: "/api/nots/nepse-data/market-open",
                body: None,
                referer: None,
                timeout: None,
            })
            .await?;

        let seed_index = usize::try_from(market.id)
            .ok()
            .filter(|&idx| idx < POST_CODE_SEEDS.len())
            .ok_or(crate::ClientError::InvalidVerificationSeed(market.id))?;

        let state = self.write_session().set_verification_seed(seed_index);
        self.inner.store.save(state).await?;

        Ok(())
    }

    /// Refreshes the current session with its stored refresh token.
    ///
    /// Overlaps lazy Wasm compilation with the `/api/authenticate/refresh-token` POST request.
    pub(crate) async fn refresh(&self, referer: Option<&str>) -> Result<(), crate::ClientError> {
        let refresh_token = self.read_session().refresh_token();
        if refresh_token.is_empty() {
            return Err(crate::ClientError::MissingRefreshToken);
        }

        let payload = serde_json::to_vec(&RefreshTokenRequest {
            refresh_token: refresh_token.as_str(),
        })?;
        drop(refresh_token);

        let (compiled, auth_resp) = crate::client::try_join2(
            self.compiled_wasm(),
            self.request_json_direct::<auth::AuthResponse>(RequestOptions {
                method: Method::POST,
                path: "/api/authenticate/refresh-token",
                body: Some(Bytes::from(payload)),
                referer,
                timeout: None,
            }),
        )
        .await?;

        self.commit_auth_response(compiled, auth_resp, false).await?;
        let state = self.read_session().clone_state();
        self.inner.store.save(state).await?;
        Ok(())
    }

    /// Computes the POST verification `id` directly from an already-acquired [`AuthSnapshot`].
    pub(crate) fn verification_code_from_snapshot(
        snapshot: &AuthSnapshot,
        mode: PostVerificationMode,
    ) -> Result<i32, crate::ClientError> {
        let day = i32::from(crate::client::date::CivilDate::today_local().day());
        compute_post_verification_code(
            snapshot.verification_seed_index,
            day,
            snapshot.proof_salts,
            mode,
        )
    }

    /// Returns an authenticated [`AuthSnapshot`], running initial authentication once if needed.
    ///
    /// The fast path acquires a nanosecond synchronous read lock with zero heap allocations.
    pub(crate) async fn authenticated_snapshot(&self) -> Result<AuthSnapshot, crate::ClientError> {
        let snap = self.read_session().snapshot();
        if snap.auth_header.is_some() {
            return Ok(snap);
        }

        let _auth_guard = self.inner.authentication_lock.lock().await;
        let snap = self.read_session().snapshot();
        if snap.auth_header.is_some() {
            return Ok(snap);
        }

        self.authenticate().await?;
        Ok(self.read_session().snapshot())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_reconstruct(token: &str, [cdx, rdx, bdx, ndx, mdx]: [usize; 5]) -> String {
        let chars: Vec<char> = token.chars().collect();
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
        result
    }

    #[test]
    fn fast_token_reconstruction_matches_reference_across_edge_cases() {
        let cases = [
            ("abcdefghijklmnopqrstuvwxyz0123456789", [2, 7, 12, 18, 25]),
            ("short", [0, 1, 2, 3, 4]),
            ("short", [10, 20, 30, 40, 50]),
            ("inverted-indices-test", [15, 5, 10, 2, 20]),
            ("αβγδεζηθικλμνξοπρστυφχψω", [2, 6, 10, 15, 20]),
        ];

        for (token, cuts) in cases {
            let fast = reconstruct_token_from_indices(token, cuts);
            let expected = reference_reconstruct(token, cuts);
            assert_eq!(fast.as_str(), expected, "mismatch for {token:?} {cuts:?}");
        }
    }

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
