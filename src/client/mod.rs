//! Client state, session persistence, and shared HTTPS transport initialization.

mod auth;
mod browser;
pub(crate) mod date;
mod error;
mod session;
pub(crate) mod transport;

pub use auth::WasmError;
pub use date::DateError;
pub use error::ClientError;

use browser::BrowserProfile;
use persistx::Persist;
use reqkit::HttpClient;
use session::SessionState;
use std::sync::Arc;
use tokio::sync::{Mutex, OnceCell, RwLock};

/// Target hostname for all HTTPS API requests.
pub(crate) const HOST: &str = "nepalstock.com";
/// Application folder name used by [`persistx::Persist`] for session storage.
const PERSISTENCE_NAMESPACE: &str = "nots";
/// Filename used to store serialized [`SessionState`] under the config directory.
const PERSISTENCE_FILE: &str = "client_state.bin";

/// Thread-safe client for authenticated Nepal Stock Exchange requests.
///
/// Clones share one session, authentication gate, WebAssembly cache, and HTTPS connection
/// pool. Endpoint methods take `&self` and can be called concurrently.
#[derive(Clone)]
pub struct Client {
    /// Lazily downloaded WebAssembly module bytes (`css.wasm`) used for token reconstruction.
    wasm_bytes: Arc<OnceCell<Vec<u8>>>,
    /// Shared authentication tokens, salts, and persistent User-Agent string.
    session: Arc<RwLock<SessionState>>,
    /// Mutex serializing initial authentication and `401` token refresh flows.
    authentication_lock: Arc<Mutex<()>>,
    /// Host-scoped HTTPS client with connection pooling and response decoding.
    https: HttpClient,
    /// Emulated browser identity (`User-Agent` and matching Client Hints / Fetch headers).
    browser: Arc<BrowserProfile>,
    /// Disk persistence handle for saving and reloading [`SessionState`].
    persist: Persist<SessionState>,
}

impl Client {
    /// Loads the persisted session and initializes the HTTP client.
    ///
    /// Authentication is lazy: the first request performs it if no access token is stored.
    /// Construct the client inside the Tokio runtime that will execute its requests.
    pub async fn new() -> Result<Self, ClientError> {
        let persist = Persist::<SessionState>::new(PERSISTENCE_NAMESPACE, PERSISTENCE_FILE);
        let mut session = persist.load()?;

        let (browser, regenerated) = BrowserProfile::resolve(&session.agent);
        if regenerated {
            session.agent = browser.user_agent().to_owned();
            persist.save(&session)?;
        }

        Ok(Self {
            wasm_bytes: Arc::new(OnceCell::new()),
            session: Arc::new(RwLock::new(session)),
            authentication_lock: Arc::new(Mutex::new(())),
            https: HttpClient::new_https(HOST)?,
            browser: Arc::new(browser),
            persist,
        })
    }
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("host", &HOST)
            .field("wasm_loaded", &self.wasm_bytes.initialized())
            .finish()
    }
}
