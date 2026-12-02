mod auth;
mod error;
mod session;
pub(crate) mod transport;

pub use error::ClientError;

use persistx::Persist;
use reqkit::HttpClient;
use session::SessionState;
use std::sync::Arc;
use tokio::sync::{Mutex, OnceCell, RwLock};
use ua::{UaStrictness::BestEffort, build_user_agent};

pub(crate) const HOST: &str = "nepalstock.com";
const PERSISTENCE_NAMESPACE: &str = "nots";
const PERSISTENCE_FILE: &str = "client_state.postcard";

/// Thread-safe client for authenticated Nepal Stock Exchange requests.
///
/// Clones share one session, authentication gate, WebAssembly cache, and HTTPS connection
/// pool. Endpoint methods take `&self` and can be called concurrently.
#[derive(Clone)]
pub struct Client {
    wasm_bytes: Arc<OnceCell<Vec<u8>>>,
    session: Arc<RwLock<SessionState>>,
    authentication_lock: Arc<Mutex<()>>,
    https: HttpClient,
    persist: Persist<SessionState>,
}

impl Client {
    /// Loads the persisted session and initializes the HTTP client.
    ///
    /// Authentication is lazy: the first request performs it if no access token is stored.
    /// Construct the client inside the Tokio runtime that will execute its requests.
    pub async fn new() -> Result<Self, ClientError> {
        let persist = Persist::<SessionState>::new(PERSISTENCE_NAMESPACE, PERSISTENCE_FILE);
        let mut session = persist.load().await?;

        if session.agent.is_empty() {
            session.agent = build_user_agent(BestEffort)?;
            persist.save(&session).await?;
        }

        Ok(Self {
            wasm_bytes: Arc::new(OnceCell::new()),
            session: Arc::new(RwLock::new(session)),
            authentication_lock: Arc::new(Mutex::new(())),
            https: HttpClient::new_https(HOST)?,
            persist,
        })
    }
}
