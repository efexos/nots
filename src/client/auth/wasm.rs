//! WebAssembly module download, one-time compilation, and Wasmi runtime wrapper.

use std::error::Error;
use std::fmt;
use std::time::Duration;

use reqkit::{HeaderValue, StatusCode, header::ACCEPT};

/// Maximum retry attempts when downloading `/assets/prod/css.wasm`.
const WASM_DOWNLOAD_ATTEMPTS: u8 = 3;
/// Base retry delay between failed Wasm download attempts.
const WASM_DOWNLOAD_RETRY_DELAY: Duration = Duration::from_millis(300);

/// Errors produced when loading, compiling, instantiating, or invoking the auth Wasm module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WasmError {
    /// The authentication module could not be compiled.
    Compilation(String),
    /// The compiled authentication module could not be instantiated.
    Instantiation(String),
    /// An exported authentication function failed or returned an invalid result.
    Function {
        /// Exported function name.
        function: String,
        /// Failure detail.
        message: String,
    },
}

impl fmt::Display for WasmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compilation(msg) => write!(f, "WebAssembly compilation failed: {msg}"),
            Self::Instantiation(msg) => write!(f, "WebAssembly instantiation failed: {msg}"),
            Self::Function { function, message } => {
                write!(f, "WebAssembly function `{function}` failed: {message}")
            }
        }
    }
}

impl Error for WasmError {}

/// Precompiled, thread-safe Wasmi [`wasmi::Engine`] and [`wasmi::Module`] cached once per client.
///
/// Cloning is cheap (`Arc`-backed inside `wasmi`), avoiding repeated module validation and
/// bytecode compilation across token refreshes and re-authentication flows.
#[derive(Clone)]
pub(crate) struct CompiledWasm {
    engine: wasmi::Engine,
    module: wasmi::Module,
}

impl CompiledWasm {
    /// Validates and compiles raw WebAssembly module bytes once.
    pub(crate) fn compile(bytes: &[u8]) -> Result<Self, WasmError> {
        let engine = wasmi::Engine::default();
        let module = wasmi::Module::new(&engine, bytes)
            .map_err(|e| WasmError::Compilation(e.to_string()))?;
        Ok(Self { engine, module })
    }

    /// Instantiates the precompiled module into a lightweight per-invocation [`WasmInstance`].
    pub(crate) fn instantiate(&self) -> Result<WasmInstance, WasmError> {
        let mut store = wasmi::Store::new(&self.engine, ());
        let linker = wasmi::Linker::<()>::new(&self.engine);
        let instance = linker
            .instantiate_and_start(&mut store, &self.module)
            .map_err(|e| WasmError::Instantiation(e.to_string()))?;

        Ok(WasmInstance { store, instance })
    }
}

/// Short-lived instantiated Wasmi execution context used inside blocking auth tasks.
pub(crate) struct WasmInstance {
    store: wasmi::Store<()>,
    instance: wasmi::Instance,
}

impl WasmInstance {
    /// Invokes a 5-argument exported function and returns its `i32` result.
    pub(crate) fn call(&mut self, name: &str, args: [i32; 5]) -> Result<i32, WasmError> {
        let func = self
            .instance
            .get_typed_func::<(i32, i32, i32, i32, i32), i32>(&self.store, name)
            .map_err(|e| WasmError::Function {
                function: name.to_owned(),
                message: format!("export not found or signature mismatch: {e}"),
            })?;

        func.call(&mut self.store, (args[0], args[1], args[2], args[3], args[4]))
            .map_err(|e| WasmError::Function {
                function: name.to_owned(),
                message: format!("call failed: {e}"),
            })
    }
}

impl crate::Client {
    /// Returns the cached precompiled `css.wasm` module, downloading and compiling it once.
    pub(crate) async fn compiled_wasm(&self) -> Result<CompiledWasm, crate::ClientError> {
        let compiled = self
            .inner
            .wasm
            .get_or_try_init(|| async {
                let bytes = self.download_wasm_bytes().await?;
                let compiled = tokio::task::spawn_blocking(move || CompiledWasm::compile(&bytes))
                    .await
                    .map_err(|error| {
                        crate::ClientError::Wasm(WasmError::Compilation(error.to_string()))
                    })??;
                Ok::<CompiledWasm, crate::ClientError>(compiled)
            })
            .await?;
        Ok(compiled.clone())
    }

    /// Downloads `/assets/prod/css.wasm` with up to three attempts on transient failures.
    async fn download_wasm_bytes(&self) -> Result<reqkit::Bytes, crate::ClientError> {
        let mut last_error = None;

        for attempt in 1..=WASM_DOWNLOAD_ATTEMPTS {
            match self
                .inner
                .https
                .get("/assets/prod/css.wasm")
                .header_typed(ACCEPT, HeaderValue::from_static("*/*"))
                .send_raw()
                .await
            {
                Ok(response) => {
                    if response.status() == StatusCode::UNAUTHORIZED {
                        return Err(crate::ClientError::Unauthorized);
                    }
                    if response.is_success() {
                        return Ok(response.into_bytes());
                    }
                    let retry_after = response.retry_after();
                    let err = response
                        .error_for_status()
                        .expect_err("non-2xx status must error");
                    last_error = Some(crate::ClientError::HttpError(err));
                    if attempt < WASM_DOWNLOAD_ATTEMPTS {
                        let delay = retry_after
                            .unwrap_or(WASM_DOWNLOAD_RETRY_DELAY)
                            .min(Duration::from_secs(5));
                        tokio::time::sleep(delay).await;
                    }
                }
                Err(err) => {
                    let delay = err
                        .retry_after()
                        .unwrap_or(WASM_DOWNLOAD_RETRY_DELAY)
                        .min(Duration::from_secs(5));
                    last_error = Some(crate::ClientError::HttpError(err));
                    if attempt < WASM_DOWNLOAD_ATTEMPTS {
                        tokio::time::sleep(delay).await;
                    }
                }
            }
        }

        Err(last_error.expect("at least one attempt was made"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasmi_compiles_once_and_instantiates_reusably() {
        // Minimal Wasm module exporting `sum5(i32, i32, i32, i32, i32) -> i32`.
        const WASM_SUM5: &[u8] = &[
            0x00, 0x61, 0x73, 0x6d, // magic
            0x01, 0x00, 0x00, 0x00, // version
            0x01, 0x0a, 0x01, 0x60, 0x05, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x01, 0x7f, // type
            0x03, 0x02, 0x01, 0x00, // function
            0x07, 0x08, 0x01, 0x04, b's', b'u', b'm', b'5', 0x00, 0x00, // export
            0x0a, 0x12, 0x01, 0x10, 0x00, // code
            0x20, 0x00, 0x20, 0x01, 0x6a, // local.get 0, 1, i32.add
            0x20, 0x02, 0x6a, // local.get 2, i32.add
            0x20, 0x03, 0x6a, // local.get 3, i32.add
            0x20, 0x04, 0x6a, // local.get 4, i32.add
            0x0b, // end
        ];

        let compiled = CompiledWasm::compile(WASM_SUM5).unwrap();
        let cloned = compiled.clone();

        let mut inst1 = compiled.instantiate().unwrap();
        assert_eq!(inst1.call("sum5", [1, 2, 3, 4, 5]).unwrap(), 15);
        assert!(inst1.call("missing", [0; 5]).is_err());

        let mut inst2 = cloned.instantiate().unwrap();
        assert_eq!(inst2.call("sum5", [10, 20, 30, 40, 50]).unwrap(), 150);
    }
}
