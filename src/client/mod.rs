//! Client state, builder configuration, session persistence, and HTTPS transport setup.

mod auth;
mod browser;
pub(crate) mod date;
mod error;
mod session;
pub(crate) mod transport;

pub use auth::WasmError;
pub use date::DateError;
pub use error::ClientError;

use std::path::PathBuf;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use auth::CompiledWasm;
use browser::BrowserProfile;
use keycrypt::Key;
use reqkit::{HttpClient, HttpHook, HttpProtocol, TlsConfig};
use session::{SessionCache, SessionStorageConfig, SessionStore};
use tokio::sync::{Mutex, OnceCell};
use transport::TracingHttpHook;
use ua::{GeneratedUa, Preset};

/// Concurrently polls two fallible futures to completion, short-circuiting on the first error,
/// without requiring the `tokio/macros` proc-macro feature in library builds.
pub(crate) async fn try_join2<F1, F2, T1, T2, E>(f1: F1, f2: F2) -> Result<(T1, T2), E>
where
    F1: std::future::Future<Output = Result<T1, E>>,
    F2: std::future::Future<Output = Result<T2, E>>,
{
    let mut f1 = std::pin::pin!(f1);
    let mut f2 = std::pin::pin!(f2);
    let mut out1: Option<T1> = None;
    let mut out2: Option<T2> = None;

    std::future::poll_fn(|cx| {
        if out1.is_none() {
            match f1.as_mut().poll(cx) {
                std::task::Poll::Ready(Ok(val)) => out1 = Some(val),
                std::task::Poll::Ready(Err(err)) => return std::task::Poll::Ready(Err(err)),
                std::task::Poll::Pending => {}
            }
        }
        if out2.is_none() {
            match f2.as_mut().poll(cx) {
                std::task::Poll::Ready(Ok(val)) => out2 = Some(val),
                std::task::Poll::Ready(Err(err)) => return std::task::Poll::Ready(Err(err)),
                std::task::Poll::Pending => {}
            }
        }
        if out1.is_some() && out2.is_some() {
            std::task::Poll::Ready(Ok((
                out1.take().expect("checked is_some"),
                out2.take().expect("checked is_some"),
            )))
        } else {
            std::task::Poll::Pending
        }
    })
    .await
}

/// Target hostname for all HTTPS API requests.
pub(crate) const HOST: &str = "nepalstock.com";

/// Default request IO timeout for regular API requests.
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Default TCP connect timeout.
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Default HTTP/2 keep-alive PING interval.
const DEFAULT_HTTP2_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(20);
/// Default HTTP/2 keep-alive PING acknowledgement timeout.
const DEFAULT_HTTP2_KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(10);
/// Default maximum concurrent page requests during paginated downloads.
pub(crate) const DEFAULT_MAX_CONCURRENT_PAGES: usize = 3;
/// Default minimum start interval between consecutive paginated page requests.
pub(crate) const DEFAULT_PAGE_REQUEST_INTERVAL: Duration = Duration::from_millis(100);
/// Default per-attempt timeout for a single paginated page request.
pub(crate) const DEFAULT_PAGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Pagination and concurrency settings stored on [`ClientInner`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct PaginationConfig {
    pub(crate) max_concurrent_pages: usize,
    pub(crate) request_interval: Duration,
    pub(crate) page_timeout: Duration,
}

impl Default for PaginationConfig {
    fn default() -> Self {
        Self {
            max_concurrent_pages: DEFAULT_MAX_CONCURRENT_PAGES,
            request_interval: DEFAULT_PAGE_REQUEST_INTERVAL,
            page_timeout: DEFAULT_PAGE_REQUEST_TIMEOUT,
        }
    }
}

/// Optional browser identity override configured on [`ClientBuilder`].
enum BrowserOverride {
    Auto,
    Preset(Preset),
    Generated(Box<GeneratedUa>),
}

/// Shared interior state wrapped in a single [`Arc`] so [`Client::clone`] is a single atomic
/// increment with zero heap allocations.
pub(crate) struct ClientInner {
    /// Lazily downloaded and precompiled WebAssembly module (`css.wasm`).
    pub(crate) wasm: OnceCell<CompiledWasm>,
    /// Shared authentication tokens, salts, and precomputed `Authorization` header.
    pub(crate) session: RwLock<SessionCache>,
    /// Mutex serializing initial authentication and `401` token refresh flows.
    pub(crate) authentication_lock: Mutex<()>,
    /// Host-scoped pooled HTTPS client (`reqkit` 0.3) with static default browser headers.
    pub(crate) https: HttpClient,
    /// Active emulated browser identity (`User-Agent` and matching Client Hints).
    pub(crate) browser: BrowserProfile,
    /// Encrypted disk or ephemeral in-memory persistence handle for session state.
    pub(crate) store: SessionStore,
    /// Bounded concurrency and pacing policy for paginated downloads.
    pub(crate) pagination: PaginationConfig,
}

/// Fluent builder for constructing a customized [`Client`].
///
/// Created via [`Client::builder`]. Defaults match [`Client::new`]:
/// - OS-keychain-encrypted session persistence via `keycrypt` + `persistx` (with automatic
///   ephemeral fallback in headless environments without a keychain daemon)
/// - Emulated reduced browser `User-Agent` + matching `Sec-CH-UA*` / `Sec-Fetch-*` headers
/// - HTTP/2 preferred with adaptive flow control, keep-alive PINGs, and OS-verified TLS
/// - Bounded concurrent pagination (3 in-flight pages, 100 ms start pacing, 15 s page timeout)
pub struct ClientBuilder {
    timeout: Duration,
    connect_timeout: Option<Duration>,
    max_body_bytes: usize,
    protocol: HttpProtocol,
    tls_config: Option<TlsConfig>,
    http_hook: Option<Arc<dyn HttpHook>>,
    browser_override: BrowserOverride,
    storage: SessionStorageConfig,
    pagination: PaginationConfig,
}

impl Default for ClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientBuilder {
    /// Creates a new [`ClientBuilder`] with production defaults.
    #[must_use]
    pub fn new() -> Self {
        Self {
            timeout: DEFAULT_REQUEST_TIMEOUT,
            connect_timeout: Some(DEFAULT_CONNECT_TIMEOUT),
            max_body_bytes: HttpClient::DEFAULT_MAX_BODY_BYTES,
            protocol: HttpProtocol::Http2Preferred,
            tls_config: None,
            http_hook: None,
            browser_override: BrowserOverride::Auto,
            storage: SessionStorageConfig::default(),
            pagination: PaginationConfig::default(),
        }
    }

    /// Sets the IO timeout for individual API requests (default: `30s`).
    #[must_use]
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets the TCP connect timeout (`None` disables the separate connect timeout; default: `10s`).
    #[must_use]
    pub const fn connect_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Sets the maximum permitted response body size (both compressed wire bytes and decoded output).
    #[must_use]
    pub const fn max_body_bytes(mut self, max_bytes: usize) -> Self {
        self.max_body_bytes = max_bytes;
        self
    }

    /// Configures the HTTP protocol negotiation strategy (default: [`HttpProtocol::Http2Preferred`]).
    #[must_use]
    pub const fn protocol(mut self, protocol: HttpProtocol) -> Self {
        self.protocol = protocol;
        self
    }

    /// Supplies a reusable or custom [`TlsConfig`] (for example, to share an initialized platform
    /// certificate verifier across clients or provide custom intermediate/root certificates).
    #[must_use]
    pub fn tls_config(mut self, tls_config: impl Into<TlsConfig>) -> Self {
        self.tls_config = Some(tls_config.into());
        self
    }

    /// Registers a custom [`HttpHook`] for request/response observability.
    ///
    /// When unset, `nots` installs a lightweight `tracing` hook automatically.
    #[must_use]
    pub fn http_hook<H: HttpHook>(mut self, hook: H) -> Self {
        self.http_hook = Some(Arc::new(hook));
        self
    }

    /// Forces a curated [`ua::Preset`] browser identity (and matching Client Hints).
    #[must_use]
    pub fn user_agent_preset(mut self, preset: Preset) -> Self {
        self.browser_override = BrowserOverride::Preset(preset);
        self
    }

    /// Uses a caller-provided [`ua::GeneratedUa`] browser identity (and matching Client Hints).
    #[must_use]
    pub fn generated_ua(mut self, generated: GeneratedUa) -> Self {
        self.browser_override = BrowserOverride::Generated(Box::new(generated));
        self
    }

    /// Overrides the on-disk session file path (default: `<config_dir>/nots/client_state.bin`).
    #[must_use]
    pub fn session_path(mut self, path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        self.storage = match self.storage {
            SessionStorageConfig::EncryptedKey { key, .. } => SessionStorageConfig::EncryptedKey {
                key,
                path: Some(path),
            },
            SessionStorageConfig::Auto { .. } | SessionStorageConfig::Ephemeral => {
                SessionStorageConfig::Auto { path: Some(path) }
            }
        };
        self
    }

    /// Encrypts persisted session state on disk with an explicit 32-byte [`keycrypt::Key`].
    ///
    /// Ideal for headless Linux servers, containers, or CI where no OS keychain daemon is running
    /// but encrypted session reuse across restarts is still desired.
    #[must_use]
    pub fn encryption_key(mut self, key: Key) -> Self {
        let path = match self.storage {
            SessionStorageConfig::Auto { path } | SessionStorageConfig::EncryptedKey { path, .. } => {
                path
            }
            SessionStorageConfig::Ephemeral => None,
        };
        self.storage = SessionStorageConfig::EncryptedKey { key, path };
        self
    }

    /// Disables disk persistence and OS keychain access, storing session state only in memory.
    ///
    /// Ideal for ephemeral jobs, serverless functions, benchmarks, and isolated unit tests.
    #[must_use]
    pub fn ephemeral(mut self) -> Self {
        self.storage = SessionStorageConfig::Ephemeral;
        self
    }

    /// Sets the maximum number of concurrent in-flight page requests during paginated downloads
    /// (default: `3`, clamped to `1..=16`).
    #[must_use]
    pub fn max_concurrent_pages(mut self, max_concurrent: usize) -> Self {
        self.pagination.max_concurrent_pages = max_concurrent.clamp(1, 16);
        self
    }

    /// Sets the minimum start interval between consecutive paginated page requests (default: `100ms`).
    #[must_use]
    pub const fn page_request_interval(mut self, interval: Duration) -> Self {
        self.pagination.request_interval = interval;
        self
    }

    /// Sets the per-attempt timeout for a single paginated page request (default: `15s`).
    #[must_use]
    pub const fn page_timeout(mut self, timeout: Duration) -> Self {
        self.pagination.page_timeout = timeout;
        self
    }

    /// Loads session state, initializes browser emulation and pooled HTTPS transport, and
    /// returns a ready [`Client`].
    pub async fn build(self) -> Result<Client, ClientError> {
        let (store, mut session, mut needs_save) = SessionStore::open(self.storage).await?;

        let browser = match self.browser_override {
            BrowserOverride::Auto => {
                let (profile, regenerated) = BrowserProfile::resolve(&session.agent);
                if regenerated {
                    session.agent = profile.user_agent().to_owned();
                    needs_save = true;
                }
                profile
            }
            BrowserOverride::Preset(preset) => {
                let profile = BrowserProfile::from_preset(preset);
                if session.agent != profile.user_agent() {
                    session.agent = profile.user_agent().to_owned();
                    needs_save = true;
                }
                profile
            }
            BrowserOverride::Generated(generated) => {
                let profile = BrowserProfile::from_generated(*generated);
                if session.agent != profile.user_agent() {
                    session.agent = profile.user_agent().to_owned();
                    needs_save = true;
                }
                profile
            }
        };

        if needs_save && store.is_persistent() {
            store.save(session.clone()).await?;
        }

        let mut http_builder = HttpClient::builder(HOST)
            .timeout(self.timeout)
            .connect_timeout(self.connect_timeout)
            .max_body_bytes(self.max_body_bytes)
            .protocol(self.protocol)
            .tcp_nodelay(true)
            .tcp_keepalive(Some(Duration::from_secs(30)))
            .pool_idle_timeout(Some(Duration::from_secs(60)))
            .pool_max_idle_per_host(16)
            .http2_adaptive_window(true)
            .http2_keep_alive_interval(Some(DEFAULT_HTTP2_KEEP_ALIVE_INTERVAL))
            .http2_keep_alive_timeout(DEFAULT_HTTP2_KEEP_ALIVE_TIMEOUT)
            .http2_keep_alive_while_idle(true)
            .default_headers(browser.to_default_headers())
            .no_default_user_agent()
            .auto_accept_encoding(true);

        if let Some(tls) = self.tls_config {
            http_builder = http_builder.tls_config(tls);
        }

        http_builder = match self.http_hook {
            Some(hook) => http_builder.hook_arc(hook),
            None => http_builder.hook(TracingHttpHook),
        };

        let https = http_builder.build()?;

        Ok(Client {
            inner: Arc::new(ClientInner {
                wasm: OnceCell::new(),
                session: RwLock::new(SessionCache::new(session)),
                authentication_lock: Mutex::new(()),
                https,
                browser,
                store,
                pagination: self.pagination,
            }),
        })
    }
}

impl std::fmt::Debug for ClientBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientBuilder")
            .field("host", &HOST)
            .field("timeout", &self.timeout)
            .field("connect_timeout", &self.connect_timeout)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("protocol", &self.protocol)
            .field("pagination", &self.pagination)
            .finish_non_exhaustive()
    }
}

/// Thread-safe asynchronous client for Nepal Stock Exchange requests.
///
/// Cloning `Client` is a single atomic reference-count increment (`Arc` clone) with zero heap
/// allocations. All clones share the same session cache, authentication gate, compiled
/// WebAssembly module, encrypted persistence handle, and pooled HTTPS transport.
#[derive(Clone)]
pub struct Client {
    pub(crate) inner: Arc<ClientInner>,
}

impl Client {
    /// Loads the persisted session and initializes the HTTPS client with default settings.
    ///
    /// Authentication is lazy: the first request authenticates if no access token is stored.
    /// Construct the client inside the Tokio runtime that will execute its requests.
    ///
    /// For custom timeouts, TLS configuration, headless encryption keys, browser presets, or
    /// ephemeral in-memory sessions, use [`Client::builder`].
    pub async fn new() -> Result<Self, ClientError> {
        ClientBuilder::new().build().await
    }

    /// Starts building a customized [`Client`].
    #[must_use]
    pub fn builder() -> ClientBuilder {
        ClientBuilder::new()
    }

    /// Returns the active emulated browser `User-Agent` header string.
    #[must_use]
    pub fn user_agent(&self) -> &str {
        self.inner.browser.user_agent()
    }

    /// Returns `true` if a non-empty access token is currently cached in memory.
    #[must_use]
    pub fn is_authenticated(&self) -> bool {
        self.read_session().has_access_token()
    }

    /// Clears cached access and refresh tokens from memory and persists the cleared state
    /// (preserving the emulated browser identity).
    pub async fn clear_session(&self) -> Result<(), ClientError> {
        let _auth_guard = self.inner.authentication_lock.lock().await;
        let state = self.write_session().clear_tokens();
        self.inner.store.save(state).await
    }

    /// Acquires the short-lived synchronous session read lock (recovering cleanly on poison).
    #[inline]
    pub(crate) fn read_session(&self) -> RwLockReadGuard<'_, SessionCache> {
        self.inner
            .session
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Acquires the short-lived synchronous session write lock (recovering cleanly on poison).
    #[inline]
    pub(crate) fn write_session(&self) -> RwLockWriteGuard<'_, SessionCache> {
        self.inner
            .session
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Clears in-memory access and refresh tokens without touching disk.
    pub(crate) fn clear_tokens_in_memory(&self) {
        self.write_session().clear_tokens();
    }

    /// Returns the configured pagination concurrency and pacing settings.
    #[inline]
    pub(crate) fn pagination_config(&self) -> PaginationConfig {
        self.inner.pagination
    }
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("host", &HOST)
            .field("authenticated", &self.is_authenticated())
            .field("wasm_compiled", &self.inner.wasm.initialized())
            .field("persistent", &self.inner.store.is_persistent())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn builder_creates_ephemeral_client_with_custom_preset_and_settings() {
        let client = Client::builder()
            .ephemeral()
            .user_agent_preset(Preset::ChromeMacOS)
            .timeout(Duration::from_secs(20))
            .max_concurrent_pages(4)
            .page_request_interval(Duration::from_millis(50))
            .page_timeout(Duration::from_secs(10))
            .build()
            .await
            .expect("ephemeral client should build offline");

        assert_eq!(client.user_agent(), Preset::ChromeMacOS.user_agent());
        assert!(!client.is_authenticated());
        assert_eq!(client.pagination_config().max_concurrent_pages, 4);
        assert_eq!(
            client.pagination_config().request_interval,
            Duration::from_millis(50)
        );
        assert_eq!(
            client.pagination_config().page_timeout,
            Duration::from_secs(10)
        );

        let cloned = client.clone();
        assert!(Arc::ptr_eq(&client.inner, &cloned.inner));
    }

    #[tokio::test]
    async fn try_join2_runs_both_and_short_circuits_on_error() {
        let ok = try_join2(
            async { Ok::<_, &'static str>(10u32) },
            async {
                tokio::task::yield_now().await;
                Ok::<_, &'static str>(20u32)
            },
        )
        .await;
        assert_eq!(ok, Ok((10, 20)));

        let err1 = try_join2(
            async { Err::<u32, _>("first") },
            async { Ok::<u32, _>(2) },
        )
        .await;
        assert_eq!(err1, Err("first"));

        let err2 = try_join2(
            async {
                tokio::task::yield_now().await;
                Ok::<u32, _>(1)
            },
            async { Err::<u32, _>("second") },
        )
        .await;
        assert_eq!(err2, Err("second"));
    }
}
