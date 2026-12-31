//! Persisted credentials, encrypted storage, and lock-optimized session cache.
//!
//! Session credentials are held in zeroized, redacted [`keycrypt::SecretString`] containers
//! and persisted via [`persistx`] 2.0 (`PXF2` integrity framing, advisory file locking,
//! rotating backups, and `0o600` Unix permissions) with an AES-256-GCM [`keycrypt::Vault`]
//! custom [`persistx::Format`]. All synchronous disk and keychain I/O is offloaded onto
//! Tokio's blocking pool so async worker threads are never stalled.

#[cfg(all(
    feature = "keychain",
    any(target_os = "macos", target_os = "linux", windows)
))]
use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(all(
    feature = "keychain",
    any(target_os = "macos", target_os = "linux", windows)
))]
use std::sync::RwLock;
use std::time::Duration;

#[cfg(all(
    feature = "keychain",
    any(target_os = "macos", target_os = "linux", windows)
))]
use keycrypt::KeyStore;
use keycrypt::{
    CryptoError, EnvelopeFormat, Key, MemoryKeyStore, SecretBytes, SecretString, Vault,
    constant_time_eq,
};
use persistx::{
    BinaryFormat, CodecError, Compression, Decoder, DecoderLimits, Durability, Encoder,
    EnvelopeMode, Format, IntegrityError, LoadSource, LockMode, MemoryBackend, Persist,
    PersistCodec, PersistError, StorageScope,
};
use reqkit::HeaderValue;

use crate::ClientError;

/// Application folder name used by [`persistx::Persist`] for session storage.
const PERSISTENCE_NAMESPACE: &str = "nots";
/// Filename used to store encrypted [`SessionState`] under the config directory.
const PERSISTENCE_FILE: &str = "client_state.bin";
/// Dedicated OS keychain service identifier isolating `nots` from other `keycrypt` consumers.
#[cfg(all(
    feature = "keychain",
    any(target_os = "macos", target_os = "linux", windows)
))]
const KEYCHAIN_SERVICE: &str = "nots";
/// Active key identifier stored inside the [`keycrypt::Vault`].
const SESSION_KEY_ID: &str = "session_v1";
/// Domain-separation AAD bound to every encrypted session payload.
const SESSION_AAD: &[u8] = b"nots:session:v2";
/// `PXF2` schema version stamped into encrypted session files.
const SESSION_SCHEMA_VERSION: u32 = 2;
/// Rotating backup generations kept alongside `client_state.bin`.
const SESSION_BACKUP_GENERATIONS: usize = 2;
/// Upper bound on session file size read from disk (1 MiB).
const MAX_SESSION_FILE_BYTES: u64 = 1024 * 1024;
/// Minimum age before orphaned `.tmp.*` files are swept at startup.
const STALE_TEMP_MIN_AGE: Duration = Duration::from_secs(300);

/// Tight binary decoder limits for session state payloads.
const fn session_decoder_limits() -> DecoderLimits {
    DecoderLimits::new()
        .with_max_depth(8)
        .with_max_allocation(256 * 1024)
        .with_max_elements(1024)
}

/// Serializable client session state persisted between runs.
///
/// Access and refresh tokens are wrapped in [`SecretString`] so they are zeroized on drop,
/// redacted in `Debug`/`Display` output, and compared in constant time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionState {
    /// Reconstructed bearer token sent in the `Authorization: Salter <token>` header.
    pub(crate) access_token: SecretString,
    /// Reconstructed refresh token used to renew expired access tokens.
    pub(crate) refresh_token: SecretString,
    /// Salts returned by the most recent authentication or refresh response.
    pub(crate) salts: [i32; 5],
    /// Salts from the initial proof response, used in POST body verification codes.
    pub(crate) proof_salts: [i32; 5],
    /// Server-reported timestamp from the last authentication/refresh response.
    pub(crate) timestamp: u64,
    /// Display flag returned by the authentication endpoint.
    pub(crate) is_display_active: bool,
    /// Optional popup document identifier returned by the authentication endpoint.
    pub(crate) popup_doc_for: Option<String>,
    /// Persisted browser `User-Agent` header value generated once per state file.
    pub(crate) agent: String,
    /// Market-open status identifier used as the lookup index into `POST_CODE_SEEDS`.
    pub(crate) verification_seed_index: usize,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            access_token: SecretString::new(String::new()),
            refresh_token: SecretString::new(String::new()),
            salts: [0; 5],
            proof_salts: [0; 5],
            timestamp: 0,
            is_display_active: false,
            popup_doc_for: None,
            agent: String::new(),
            verification_seed_index: 0,
        }
    }
}

impl PersistCodec for SessionState {
    fn encode(&self, encoder: &mut Encoder) {
        encoder.write_str(self.access_token.as_str());
        encoder.write_str(self.refresh_token.as_str());
        encoder.write(&self.salts);
        encoder.write(&self.proof_salts);
        encoder.write(&self.timestamp);
        encoder.write(&self.is_display_active);
        encoder.write(&self.popup_doc_for);
        encoder.write(&self.agent);
        encoder.write(&self.verification_seed_index);
    }

    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, CodecError> {
        let access_token = SecretString::from(decoder.read_str()?);
        let refresh_token = SecretString::from(decoder.read_str()?);
        let salts = decoder.read()?;
        let proof_salts = decoder.read()?;
        let timestamp = decoder.read()?;
        let is_display_active = decoder.read()?;
        let popup_doc_for = decoder.read()?;
        let agent = decoder.read()?;
        let verification_seed_index = decoder.read()?;

        Ok(Self {
            access_token,
            refresh_token,
            salts,
            proof_salts,
            timestamp,
            is_display_active,
            popup_doc_for,
            agent,
            verification_seed_index,
        })
    }
}

/// Fast-path snapshot read once per request under a short synchronous read lock.
#[derive(Clone)]
pub(crate) struct AuthSnapshot {
    /// Precomputed sensitive `Authorization: Salter <token>` header value.
    pub(crate) auth_header: Option<HeaderValue>,
    /// Market status seed index for POST body verification codes.
    pub(crate) verification_seed_index: usize,
    /// Initial proof salts for POST body verification codes.
    pub(crate) proof_salts: [i32; 5],
}

impl AuthSnapshot {
    /// Compares two optional auth headers in constant time.
    pub(crate) fn same_auth_header(a: &Option<HeaderValue>, b: &Option<HeaderValue>) -> bool {
        match (a, b) {
            (Some(lhs), Some(rhs)) => constant_time_eq(lhs.as_bytes(), rhs.as_bytes()),
            (None, None) => true,
            _ => false,
        }
    }
}

/// Bundle of reconstructed credentials and metadata committed after auth or refresh.
pub(crate) struct AuthUpdate {
    pub(crate) access_token: SecretString,
    pub(crate) refresh_token: SecretString,
    pub(crate) salts: [i32; 5],
    pub(crate) is_initial_auth: bool,
    pub(crate) timestamp: u64,
    pub(crate) is_display_active: bool,
    pub(crate) popup_doc_for: Option<String>,
}

/// In-memory session state paired with a precomputed `Authorization` [`HeaderValue`].
///
/// Cloning [`HeaderValue`] is a zero-allocation `Bytes` refcount bump, eliminating per-request
/// `format!("Salter ...")` allocations and header parsing on hot paths.
pub(crate) struct SessionCache {
    state: SessionState,
    auth_header: Option<HeaderValue>,
}

impl SessionCache {
    /// Creates a new cache from an initial [`SessionState`].
    pub(crate) fn new(state: SessionState) -> Self {
        let auth_header = build_auth_header(state.access_token.as_str());
        Self { state, auth_header }
    }

    /// Returns `true` if a non-empty access token is currently cached.
    #[inline]
    pub(crate) fn has_access_token(&self) -> bool {
        !self.state.access_token.is_empty()
    }

    /// Snapshots authorization and POST-verification inputs in one lock acquisition.
    #[inline]
    pub(crate) fn snapshot(&self) -> AuthSnapshot {
        AuthSnapshot {
            auth_header: self.auth_header.clone(),
            verification_seed_index: self.state.verification_seed_index,
            proof_salts: self.state.proof_salts,
        }
    }

    /// Returns a cloned snapshot of the precomputed authorization header.
    #[inline]
    pub(crate) fn auth_header(&self) -> Option<HeaderValue> {
        self.auth_header.clone()
    }

    /// Returns a cloned zeroized copy of the stored refresh token.
    pub(crate) fn refresh_token(&self) -> SecretString {
        self.state.refresh_token.clone()
    }

    /// Returns a cloned full [`SessionState`] for persistence.
    pub(crate) fn clone_state(&self) -> SessionState {
        self.state.clone()
    }

    /// Commits reconstructed tokens and server metadata into memory.
    pub(crate) fn update_auth(&mut self, update: AuthUpdate) {
        self.auth_header = build_auth_header(update.access_token.as_str());
        self.state.access_token = update.access_token;
        self.state.refresh_token = update.refresh_token;
        self.state.salts = update.salts;
        if update.is_initial_auth {
            self.state.proof_salts = update.salts;
        }
        self.state.timestamp = update.timestamp;
        self.state.is_display_active = update.is_display_active;
        self.state.popup_doc_for = update.popup_doc_for;
    }

    /// Updates the POST verification seed index and returns a snapshot for persistence.
    pub(crate) fn set_verification_seed(&mut self, seed_index: usize) -> SessionState {
        self.state.verification_seed_index = seed_index;
        self.state.clone()
    }

    /// Clears in-memory access and refresh tokens (wiping previous [`SecretString`] buffers).
    pub(crate) fn clear_tokens(&mut self) -> SessionState {
        self.state.access_token = SecretString::new(String::new());
        self.state.refresh_token = SecretString::new(String::new());
        self.auth_header = None;
        self.state.clone()
    }
}

/// Builds a sensitive-marked `Authorization: Salter <token>` header value.
fn build_auth_header(access_token: &str) -> Option<HeaderValue> {
    if access_token.is_empty() {
        return None;
    }
    let mut raw = String::with_capacity("Salter ".len() + access_token.len());
    raw.push_str("Salter ");
    raw.push_str(access_token);
    let mut value = HeaderValue::from_str(&raw).ok()?;
    value.set_sensitive(true);
    Some(value)
}

/// Thread-safe write-through cache wrapping a [`KeyStore`] to avoid repeated OS keychain IPC.
#[cfg(all(
    feature = "keychain",
    any(target_os = "macos", target_os = "linux", windows)
))]
struct CachedKeyStore<S> {
    inner: S,
    cache: RwLock<HashMap<String, Key>>,
}

#[cfg(all(
    feature = "keychain",
    any(target_os = "macos", target_os = "linux", windows)
))]
impl<S> CachedKeyStore<S> {
    fn new(inner: S) -> Self {
        Self {
            inner,
            cache: RwLock::new(HashMap::new()),
        }
    }
}

#[cfg(all(
    feature = "keychain",
    any(target_os = "macos", target_os = "linux", windows)
))]
impl<S: KeyStore> KeyStore for CachedKeyStore<S> {
    fn load_key(&self, id: &str) -> Result<Option<Key>, CryptoError> {
        if let Ok(guard) = self.cache.read()
            && let Some(key) = guard.get(id)
        {
            return Ok(Some(key.clone()));
        }

        let loaded = self.inner.load_key(id)?;
        if let Some(ref key) = loaded
            && let Ok(mut guard) = self.cache.write()
        {
            guard.insert(id.to_owned(), key.clone());
        }
        Ok(loaded)
    }

    fn store_key(&self, id: &str, key: &Key) -> Result<(), CryptoError> {
        self.inner.store_key(id, key)?;
        if let Ok(mut guard) = self.cache.write() {
            guard.insert(id.to_owned(), key.clone());
        }
        Ok(())
    }

    fn delete_key(&self, id: &str) -> Result<bool, CryptoError> {
        let deleted = self.inner.delete_key(id)?;
        if let Ok(mut guard) = self.cache.write() {
            guard.remove(id);
        }
        Ok(deleted)
    }
}

/// Shared cryptographic vault backing encrypted session persistence.
#[derive(Clone)]
enum SessionVault {
    #[cfg(all(
        feature = "keychain",
        any(target_os = "macos", target_os = "linux", windows)
    ))]
    Keychain(Arc<Vault<CachedKeyStore<keycrypt::KeychainStore>>>),
    Memory(Arc<Vault<MemoryKeyStore>>),
}

impl SessionVault {
    #[cfg(all(
        feature = "keychain",
        any(target_os = "macos", target_os = "linux", windows)
    ))]
    fn keychain() -> Result<Self, CryptoError> {
        let store = CachedKeyStore::new(keycrypt::KeychainStore::new(KEYCHAIN_SERVICE));
        let vault = Vault::builder(store)
            .active_key_id(SESSION_KEY_ID)
            .aad(SESSION_AAD)
            .format(EnvelopeFormat::V2)
            .build()?;
        Ok(Self::Keychain(Arc::new(vault)))
    }

    fn with_key(key: Key) -> Result<Self, CryptoError> {
        let store = MemoryKeyStore::with_key(SESSION_KEY_ID, key);
        let vault = Vault::builder(store)
            .active_key_id(SESSION_KEY_ID)
            .aad(SESSION_AAD)
            .format(EnvelopeFormat::V2)
            .build()?;
        Ok(Self::Memory(Arc::new(vault)))
    }

    #[cfg(all(
        feature = "keychain",
        any(target_os = "macos", target_os = "linux", windows)
    ))]
    fn init_key(&self) -> Result<(), CryptoError> {
        match self {
            Self::Keychain(v) => v.init_key(),
            Self::Memory(v) => v.init_key(),
        }
    }

    fn encrypt_bytes(&self, plaintext: &[u8]) -> Result<String, CryptoError> {
        match self {
            #[cfg(all(
                feature = "keychain",
                any(target_os = "macos", target_os = "linux", windows)
            ))]
            Self::Keychain(v) => v.encrypt_bytes(plaintext),
            Self::Memory(v) => v.encrypt_bytes(plaintext),
        }
    }

    fn decrypt_bytes(&self, encoded: &str) -> Result<SecretBytes, CryptoError> {
        match self {
            #[cfg(all(
                feature = "keychain",
                any(target_os = "macos", target_os = "linux", windows)
            ))]
            Self::Keychain(v) => v.decrypt_bytes(encoded),
            Self::Memory(v) => v.decrypt_bytes(encoded),
        }
    }
}

/// Errors produced by [`EncryptedSessionFormat`].
#[derive(Debug)]
enum EncryptedFormatError {
    Crypto(CryptoError),
    Codec(CodecError),
}

impl fmt::Display for EncryptedFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Crypto(err) => fmt::Display::fmt(err, f),
            Self::Codec(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl Error for EncryptedFormatError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Crypto(err) => Some(err),
            Self::Codec(err) => Some(err),
        }
    }
}

impl From<CryptoError> for EncryptedFormatError {
    fn from(err: CryptoError) -> Self {
        Self::Crypto(err)
    }
}

impl From<CodecError> for EncryptedFormatError {
    fn from(err: CodecError) -> Self {
        Self::Codec(err)
    }
}

/// Custom [`persistx::Format`] encrypting binary-encoded [`SessionState`] with AES-256-GCM
/// (`v2:<key_id>:<nonce>:<ct>` + domain-separated AAD) before `PXF2` envelope framing.
#[derive(Clone)]
struct EncryptedSessionFormat {
    vault: SessionVault,
    limits: DecoderLimits,
}

impl EncryptedSessionFormat {
    fn new(vault: SessionVault) -> Self {
        Self {
            vault,
            limits: session_decoder_limits(),
        }
    }
}

impl Format<SessionState> for EncryptedSessionFormat {
    type Error = EncryptedFormatError;

    fn encode(&self, value: &SessionState) -> Result<Vec<u8>, Self::Error> {
        let plaintext = SecretBytes::new(persistx::encode(value));
        let envelope = self.vault.encrypt_bytes(plaintext.as_slice())?;
        Ok(envelope.into_bytes())
    }

    fn decode(&self, bytes: &[u8]) -> Result<SessionState, Self::Error> {
        let encoded = std::str::from_utf8(bytes)
            .map_err(|_| EncryptedFormatError::Crypto(CryptoError::InvalidFormat))?;
        let plaintext = self.vault.decrypt_bytes(encoded)?;
        Ok(persistx::decode_with_limits(
            plaintext.as_slice(),
            self.limits,
        )?)
    }

    fn default_envelope_mode(&self) -> EnvelopeMode {
        EnvelopeMode::Framed
    }
}

/// Persistence strategy selected during [`crate::ClientBuilder`] configuration.
#[derive(Clone)]
pub(crate) enum SessionStorageConfig {
    /// OS keychain encrypted persistence when available, gracefully falling back to
    /// ephemeral in-memory storage in headless environments without an OS keychain.
    Auto { path: Option<PathBuf> },
    /// Encrypted disk persistence using a caller-supplied 32-byte [`keycrypt::Key`].
    EncryptedKey { key: Key, path: Option<PathBuf> },
    /// In-memory session storage only (zero disk I/O and zero keychain access).
    Ephemeral,
}

impl Default for SessionStorageConfig {
    fn default() -> Self {
        Self::Auto { path: None }
    }
}

/// Runtime persistence handle owned by [`crate::Client`].
#[derive(Clone)]
pub(crate) struct SessionStore(SessionStoreInner);

#[derive(Clone)]
enum SessionStoreInner {
    /// Encrypted, locked, backup-protected disk persistence via `persistx` + `keycrypt`.
    EncryptedDisk(Persist<SessionState, EncryptedSessionFormat>),
    /// Ephemeral in-memory persistence backed by [`persistx::MemoryBackend`].
    Memory(Persist<SessionState, BinaryFormat, MemoryBackend>),
}

impl SessionStore {
    /// Builds the persistence store and loads (or migrates) the initial [`SessionState`].
    ///
    /// Returns `(store, state, needs_resave)` where `needs_resave` is `true` when legacy
    /// plaintext state was upgraded or corrupted state was reset.
    pub(crate) async fn open(
        config: SessionStorageConfig,
    ) -> Result<(Self, SessionState, bool), ClientError> {
        match config {
            SessionStorageConfig::Ephemeral => {
                let store = Self::ephemeral();
                Ok((store, SessionState::default(), false))
            }
            SessionStorageConfig::EncryptedKey { key, path } => {
                let vault = SessionVault::with_key(key)?;
                let persist = build_encrypted_persist(vault, path);
                tokio::task::spawn_blocking(move || {
                    let (state, migrated) = load_or_migrate_encrypted(&persist)?;
                    Ok::<_, ClientError>((
                        Self(SessionStoreInner::EncryptedDisk(persist)),
                        state,
                        migrated,
                    ))
                })
                .await?
            }
            SessionStorageConfig::Auto { path } => {
                #[cfg(all(
                    feature = "keychain",
                    any(target_os = "macos", target_os = "linux", windows)
                ))]
                {
                    tokio::task::spawn_blocking(move || {
                        let vault = SessionVault::keychain()?;
                        match vault.init_key() {
                            Ok(()) => {
                                let persist = build_encrypted_persist(vault, path);
                                let (state, migrated) = load_or_migrate_encrypted(&persist)?;
                                Ok::<_, ClientError>((
                                    Self(SessionStoreInner::EncryptedDisk(persist)),
                                    state,
                                    migrated,
                                ))
                            }
                            Err(CryptoError::KeyStore(reason)) => {
                                tracing::warn!(
                                    reason = %reason,
                                    "OS keychain unavailable; falling back to ephemeral in-memory session storage"
                                );
                                Ok((Self::ephemeral(), SessionState::default(), false))
                            }
                            Err(err) => Err(ClientError::Crypto(err)),
                        }
                    })
                    .await?
                }

                #[cfg(not(all(
                    feature = "keychain",
                    any(target_os = "macos", target_os = "linux", windows)
                )))]
                {
                    let _ = path;
                    tracing::debug!(
                        "keychain feature disabled; using ephemeral in-memory session storage"
                    );
                    Ok((Self::ephemeral(), SessionState::default(), false))
                }
            }
        }
    }

    fn ephemeral() -> Self {
        Self(SessionStoreInner::Memory(
            Persist::memory(PERSISTENCE_FILE).with_schema_version(SESSION_SCHEMA_VERSION),
        ))
    }

    /// Saves `state` asynchronously without blocking Tokio worker threads.
    pub(crate) async fn save(&self, state: SessionState) -> Result<(), ClientError> {
        match &self.0 {
            SessionStoreInner::EncryptedDisk(persist) => {
                let persist = persist.clone();
                tokio::task::spawn_blocking(move || persist.save(&state))
                    .await?
                    .map_err(ClientError::from)
            }
            SessionStoreInner::Memory(persist) => persist.save(&state).map_err(ClientError::from),
        }
    }

    /// Returns `true` when this store persists encrypted state to disk.
    pub(crate) const fn is_persistent(&self) -> bool {
        matches!(self.0, SessionStoreInner::EncryptedDisk(_))
    }
}

/// Configures a disk-backed encrypted [`Persist`] handle with production durability,
/// advisory locking, rotating backups, and `PXF2` schema framing.
fn build_encrypted_persist(
    vault: SessionVault,
    path: Option<PathBuf>,
) -> Persist<SessionState, EncryptedSessionFormat> {
    let format = EncryptedSessionFormat::new(vault);
    let persist = match path {
        Some(explicit) => Persist::from_path_with_format(explicit, format),
        None => Persist::with_format(PERSISTENCE_NAMESPACE, PERSISTENCE_FILE, format)
            .with_scope(StorageScope::Config),
    };

    persist
        .with_locking(LockMode::Blocking)
        .with_backups(SESSION_BACKUP_GENERATIONS)
        .with_schema_version(SESSION_SCHEMA_VERSION)
        .with_max_file_size(Some(MAX_SESSION_FILE_BYTES))
        .with_durability(Durability::BestEffort)
        .with_compression(Compression::None)
}

/// Loads encrypted `PXF2` session state, transparently migrating legacy `nots <= 0.6.3`
/// unframed files and self-healing unrecoverable corruption.
fn load_or_migrate_encrypted(
    persist: &Persist<SessionState, EncryptedSessionFormat>,
) -> Result<(SessionState, bool), ClientError> {
    // Sweep orphaned `.tmp.*` files left behind by hard crashes.
    let _ = persist.cleanup_stale_temps(STALE_TEMP_MIN_AGE);

    match persist.load_with_report() {
        Ok(report) => {
            if let LoadSource::Backup(index) = report.source {
                tracing::warn!(
                    backup_index = index,
                    "primary session file was corrupt; recovered from rotating backup"
                );
                return Ok((report.value, true));
            }
            Ok((report.value, false))
        }
        Err(PersistError::Integrity(IntegrityError::InvalidMagic(_))) => {
            // Existing `nots <= 0.6.3` files were stored as raw unframed `persistx 1.0` bytes.
            if let Ok(Some(raw)) = persist.load_bytes()
                && let Ok(legacy) =
                    persistx::decode_with_limits::<SessionState>(&raw, session_decoder_limits())
            {
                tracing::info!(
                    "migrated legacy plaintext session state to encrypted PXF2 storage"
                );
                return Ok((legacy, true));
            }
            tracing::warn!(
                "unrecognized session state file format; starting fresh encrypted session"
            );
            Ok((SessionState::default(), true))
        }
        Err(err)
            if err.is_corrupt()
                || matches!(
                    err,
                    PersistError::RecoveryFailed { .. } | PersistError::SchemaVersionMismatch { .. }
                ) =>
        {
            tracing::warn!(
                error = %err,
                "stored session state could not be decrypted or decoded; starting fresh session"
            );
            Ok((SessionState::default(), true))
        }
        Err(err) => Err(ClientError::PersistError(err)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state() -> SessionState {
        SessionState {
            access_token: SecretString::from("access-secret-token"),
            refresh_token: SecretString::from("refresh-secret-token"),
            salts: [1, -2, 3, -4, 5],
            proof_salts: [10, 20, 30, 40, 50],
            timestamp: 1_700_000_000,
            is_display_active: true,
            popup_doc_for: Some("doc".to_owned()),
            agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36".to_owned(),
            verification_seed_index: 42,
        }
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "nots-test-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn session_state_codec_round_trip_and_redacted_debug() {
        let state = sample_state();
        let debug = format!("{state:?}");
        assert!(!debug.contains("access-secret-token"));
        assert!(!debug.contains("refresh-secret-token"));
        assert!(debug.contains("[REDACTED]"));

        let encoded = persistx::encode(&state);
        let decoded: SessionState =
            persistx::decode_with_limits(&encoded, session_decoder_limits()).unwrap();
        assert_eq!(decoded, state);
    }

    #[test]
    fn encrypted_format_protects_tokens_on_disk_and_recovers_from_backup() {
        let dir = unique_temp_dir("encrypted-backup");
        let path = dir.join("client_state.bin");
        let key = Key::generate().unwrap();
        let vault = SessionVault::with_key(key).unwrap();
        let persist = build_encrypted_persist(vault, Some(path.clone()));

        let first = sample_state();
        persist.save(&first).unwrap();

        // Confirm plaintext secrets never appear in the raw on-disk file.
        let disk_bytes = std::fs::read(&path).unwrap();
        assert!(disk_bytes.starts_with(b"PXF2"));
        assert!(
            !disk_bytes
                .windows(b"access-secret-token".len())
                .any(|w| w == b"access-secret-token")
        );

        // Save a second revision so `.bak.1` holds `first`.
        let mut second = first.clone();
        second.timestamp = 1_700_000_999;
        persist.save(&second).unwrap();

        // Corrupt the primary file and verify automatic recovery from `.bak.1`.
        let mut corrupted = std::fs::read(&path).unwrap();
        if let Some(last) = corrupted.last_mut() {
            *last ^= 0xFF;
        }
        std::fs::write(&path, &corrupted).unwrap();

        let (recovered, needs_resave) = load_or_migrate_encrypted(&persist).unwrap();
        assert!(needs_resave);
        assert_eq!(recovered, first);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_unframed_v1_session_migrates_seamlessly_to_encrypted_pxf2() {
        let dir = unique_temp_dir("legacy-migrate");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("client_state.bin");
        let legacy = sample_state();

        // Simulate `nots 0.6.3` raw unframed `persistx 1.0` file bytes.
        let raw_legacy = persistx::encode(&legacy);
        std::fs::write(&path, &raw_legacy).unwrap();

        let key = Key::generate().unwrap();
        let vault = SessionVault::with_key(key).unwrap();
        let persist = build_encrypted_persist(vault, Some(path.clone()));

        let (loaded, migrated) = load_or_migrate_encrypted(&persist).unwrap();
        assert!(migrated);
        assert_eq!(loaded, legacy);

        // Persisting the migrated state replaces the legacy file with encrypted `PXF2`.
        persist.save(&loaded).unwrap();
        let disk_bytes = std::fs::read(&path).unwrap();
        assert!(disk_bytes.starts_with(b"PXF2"));
        assert!(
            !disk_bytes
                .windows(b"refresh-secret-token".len())
                .any(|w| w == b"refresh-secret-token")
        );

        let (reloaded, needs_resave) = load_or_migrate_encrypted(&persist).unwrap();
        assert!(!needs_resave);
        assert_eq!(reloaded, legacy);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_key_self_heals_instead_of_bricking_startup() {
        let dir = unique_temp_dir("wrong-key");
        let path = dir.join("client_state.bin");
        let key_a = Key::generate().unwrap();
        let key_b = Key::generate().unwrap();

        let persist_a =
            build_encrypted_persist(SessionVault::with_key(key_a).unwrap(), Some(path.clone()));
        persist_a.save(&sample_state()).unwrap();

        let persist_b =
            build_encrypted_persist(SessionVault::with_key(key_b).unwrap(), Some(path.clone()));
        let (loaded, needs_resave) = load_or_migrate_encrypted(&persist_b).unwrap();
        assert!(needs_resave);
        assert_eq!(loaded, SessionState::default());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_cache_precomputes_sensitive_auth_header() {
        let state = sample_state();
        let mut cache = SessionCache::new(state);
        assert!(cache.has_access_token());
        let snap = cache.snapshot();
        let hv = snap.auth_header.expect("header should exist");
        assert!(hv.is_sensitive());
        assert_eq!(hv.to_str().unwrap(), "Salter access-secret-token");

        cache.clear_tokens();
        assert!(!cache.has_access_token());
        assert!(cache.auth_header().is_none());
    }
}
