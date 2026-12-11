//! WebAssembly module download and Wasmer runtime wrapper for token reconstruction.

/// Errors produced when loading, compiling, instantiating, or invoking the auth Wasm module.
#[derive(Debug, thiserror::Error)]
pub enum WasmError {
    /// The authentication module could not be compiled.
    #[error("WebAssembly compilation failed: {0}")]
    Compilation(String),
    /// The compiled authentication module could not be instantiated.
    #[error("WebAssembly instantiation failed: {0}")]
    Instantiation(String),
    /// An exported authentication function failed or returned an invalid result.
    #[error("WebAssembly function `{function}` failed: {message}")]
    Function { function: String, message: String },
}

impl From<wasmer::CompileError> for WasmError {
    fn from(error: wasmer::CompileError) -> Self {
        Self::Compilation(error.to_string())
    }
}

impl From<wasmer::InstantiationError> for WasmError {
    fn from(error: wasmer::InstantiationError) -> Self {
        Self::Instantiation(error.to_string())
    }
}

/// Thread-affine Wasmer store and instantiated module used inside blocking auth tasks.
pub(crate) struct Wasm {
    store: wasmer::Store,
    instance: Option<wasmer::Instance>,
}

impl Wasm {
    /// Creates an uninitialized Wasmer store.
    pub(crate) fn new() -> Self {
        Self {
            store: wasmer::Store::default(),
            instance: None,
        }
    }

    /// Compiles and instantiates the supplied WebAssembly module bytes.
    pub(crate) fn init(&mut self, bytes: &[u8]) -> Result<(), WasmError> {
        let module = wasmer::Module::new(&self.store, bytes)?;
        let instance = wasmer::Instance::new(&mut self.store, &module, &wasmer::imports! {})?;

        self.instance = Some(instance);
        Ok(())
    }

    /// Invokes a 5-argument exported function and returns its `i32` result.
    pub(crate) fn call(&mut self, name: &str, args: [i32; 5]) -> Result<i32, WasmError> {
        let instance = self.instance.as_ref().ok_or_else(|| WasmError::Function {
            function: "wasm".to_owned(),
            message: "module is not initialized".to_owned(),
        })?;

        let func = instance
            .exports
            .get_function(name)
            .map_err(|e| WasmError::Function {
                function: name.to_owned(),
                message: format!("export not found: {e}"),
            })?;

        let result = func
            .call(
                &mut self.store,
                &[
                    wasmer::Value::I32(args[0]),
                    wasmer::Value::I32(args[1]),
                    wasmer::Value::I32(args[2]),
                    wasmer::Value::I32(args[3]),
                    wasmer::Value::I32(args[4]),
                ],
            )
            .map_err(|e| WasmError::Function {
                function: name.to_owned(),
                message: format!("call failed: {e}"),
            })?;

        result
            .first()
            .and_then(|v| v.i32())
            .ok_or_else(|| WasmError::Function {
                function: name.to_owned(),
                message: "returned no i32 value".to_owned(),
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
