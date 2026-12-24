//! WebAssembly module download and Wasmi runtime wrapper for token reconstruction.

use std::error::Error;
use std::fmt;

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

/// Thread-affine Wasmi store and instantiated module used inside blocking auth tasks.
pub(crate) struct Wasm {
    engine: wasmi::Engine,
    store: Option<wasmi::Store<()>>,
    instance: Option<wasmi::Instance>,
}

impl Wasm {
    /// Creates an uninitialized Wasmi engine.
    pub(crate) fn new() -> Self {
        Self {
            engine: wasmi::Engine::default(),
            store: None,
            instance: None,
        }
    }

    /// Compiles and instantiates the supplied WebAssembly module bytes.
    pub(crate) fn init(&mut self, bytes: &[u8]) -> Result<(), WasmError> {
        let module = wasmi::Module::new(&self.engine, bytes)
            .map_err(|e| WasmError::Compilation(e.to_string()))?;
        let mut store = wasmi::Store::new(&self.engine, ());
        let linker = wasmi::Linker::<()>::new(&self.engine);
        let instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|e| WasmError::Instantiation(e.to_string()))?;

        self.store = Some(store);
        self.instance = Some(instance);
        Ok(())
    }

    /// Invokes a 5-argument exported function and returns its `i32` result.
    pub(crate) fn call(&mut self, name: &str, args: [i32; 5]) -> Result<i32, WasmError> {
        let (store, instance) = match (self.store.as_mut(), self.instance.as_ref()) {
            (Some(s), Some(i)) => (s, i),
            _ => {
                return Err(WasmError::Function {
                    function: "wasm".to_owned(),
                    message: "module is not initialized".to_owned(),
                });
            }
        };

        let func = instance
            .get_typed_func::<(i32, i32, i32, i32, i32), i32>(&*store, name)
            .map_err(|e| WasmError::Function {
                function: name.to_owned(),
                message: format!("export not found or signature mismatch: {e}"),
            })?;

        func.call(store, (args[0], args[1], args[2], args[3], args[4]))
            .map_err(|e| WasmError::Function {
                function: name.to_owned(),
                message: format!("call failed: {e}"),
            })
    }
}

impl crate::Client {
    /// Returns the cached `css.wasm` module bytes, downloading them once on first use.
    pub(crate) async fn wasm_bytes(&self) -> Result<Vec<u8>, crate::ClientError> {
        let bytes = self
            .wasm_bytes
            .get_or_try_init(|| async { self.download_wasm_bytes().await })
            .await?;
        Ok(bytes.clone())
    }

    /// Downloads `/assets/prod/css.wasm` with up to three attempts on transient failures.
    async fn download_wasm_bytes(&self) -> Result<Vec<u8>, crate::ClientError> {
        let mut last_error = None;

        let headers = self
            .build_headers(crate::client::transport::HeaderOptions {
                accept: "*/*",
                referer: None,
                extra_headers: &[],
            })
            .await;

        for attempt in 1..=3 {
            let req = reqkit::HttpRequest {
                method: reqkit::Method::GET,
                path: "/assets/prod/css.wasm",
                headers: headers.clone(),
                body: reqkit::Bytes::new(),
            };

            match self.https.send(req).await {
                Ok((status, _, body)) => {
                    if status == 401 {
                        return Err(crate::ClientError::Unauthorized);
                    }
                    if (200..300).contains(&status) {
                        return Ok(body.to_vec());
                    }

                    last_error = Some(crate::ClientError::HttpError(reqkit::HttpError::Status(
                        status,
                    )));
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasmi_compiles_and_calls_five_arg_export() {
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

        let mut wasm = Wasm::new();
        wasm.init(WASM_SUM5).unwrap();
        let res = wasm.call("sum5", [1, 2, 3, 4, 5]).unwrap();
        assert_eq!(res, 15);
        assert!(wasm.call("missing", [0; 5]).is_err());
    }
}
