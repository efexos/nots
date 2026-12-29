# nots

[![Crates.io](https://img.shields.io/crates/v/nots.svg)](https://crates.io/crates/nots)
[![Docs.rs](https://docs.rs/nots/badge.svg)](https://docs.rs/nots)
[![License](https://img.shields.io/crates/l/nots.svg)](#license)

An unofficial asynchronous Rust client for querying Nepal Stock Exchange (NEPSE) market data and notices.

## Disclaimer

> **Important:** `nots` is an independent, unofficial open-source project created strictly for **educational and research purposes**. It is **not affiliated with, endorsed by, sponsored by, or otherwise connected to Nepal Stock Exchange Limited (NEPSE)** or any related organization.
>
> All market data, notices, and trademarks belong to their respective owners. Users are solely responsible for complying with applicable laws, regulations, and upstream terms of service when using this library.

## Features

- **Typed asynchronous API** across market status, indices, index graphs, rankings, market/sector summaries, margin trading reports, securities, order-book depth, notices, disclosures, press releases, daily prices, and floorsheets.
- **Shared session state across `Client` clones** (`Arc`-backed `RwLock` session state, `Mutex` single-flight authentication gate, `OnceCell`-cached WebAssembly module, and pooled HTTPS transport via `reqkit`).
- **Persistent session & browser emulation** stored locally via `persistx` (`<config_dir>/nots/client_state.bin`), always emulating a real browser `User-Agent` (with matching `Sec-CH-UA*` / `Sec-Fetch-*` headers and automatic browser preset fallback in headless environments), plus automatic `401` token refresh and fallback re-authentication.
- **Bounded concurrent pagination** for daily-price, floorsheet, margin-trade, and index-history downloads (up to 3 concurrent in-flight page requests, 100 ms start pacing, and up to 6 attempts with exponential backoff on transient transport failures).
- **Cross-platform WebAssembly token reconstruction** via `wasmi`.

## TLS Certificates (`certs/`)

The upstream host (`nepalstock.com`) presents only its **leaf TLS certificate** during the TLS handshake without sending the intermediate CA certificate (**GeoTrust TLS RSA CA G1**). Because `nots` uses strict OS-verified TLS (`reqkit` / `rustls-platform-verifier`), environments that do not automatically fetch missing intermediates via AIA (or containers/minimal OS installs) may fail TLS verification until the intermediate CA certificate is installed in the system or user certificate store.

This repository and crate bundle the intermediate CA certificate in both formats:

- [`certs/GeoTrustTLSRSACAG1.pem`](certs/GeoTrustTLSRSACAG1.pem) (PEM format)
- [`certs/GeoTrustTLSRSACAG1.der`](certs/GeoTrustTLSRSACAG1.der) (DER format)

### Certificate Details

- **Subject:** `C=US, O=DigiCert Inc, OU=www.digicert.com, CN=GeoTrust TLS RSA CA G1`
- **Issuer:** `C=US, O=DigiCert Inc, OU=www.digicert.com, CN=DigiCert Global Root G2`
- **Validity:** `Nov 2 12:23:37 2017 GMT` – `Nov 2 12:23:37 2027 GMT`
- **SHA-256 Fingerprint:** `C0:6E:30:7F:7C:FC:1D:32:FA:72:A4:C0:33:C8:7B:90:01:9A:F2:16:F0:77:5D:64:97:8A:2E:CA:6C:8A:23:0E`

You can inspect and verify the bundled certificate locally before installing it:

```sh
openssl x509 -in certs/GeoTrustTLSRSACAG1.pem -noout -subject -issuer -dates -fingerprint -sha256
```

### Installing the Intermediate Certificate

> **Note:** Install this certificate as an **intermediate CA** (do not mark it as a trusted root unless required by your OS tool's store semantics; it chains up to `DigiCert Global Root G2`, which is already trusted by standard OS root stores).

#### macOS

Add the intermediate certificate to your login keychain:

```sh
security add-certificates -k ~/Library/Keychains/login.keychain-db certs/GeoTrustTLSRSACAG1.der
```

Or install it system-wide into the System keychain (requires `sudo`):

```sh
sudo security add-trusted-cert -d -r unspecified -k /Library/Keychains/System.keychain certs/GeoTrustTLSRSACAG1.pem
```

Alternatively, double-click `certs/GeoTrustTLSRSACAG1.der` or `certs/GeoTrustTLSRSACAG1.pem` to import it via **Keychain Access**.

#### Linux

**Debian / Ubuntu:**

```sh
sudo cp certs/GeoTrustTLSRSACAG1.pem /usr/local/share/ca-certificates/GeoTrustTLSRSACAG1.crt
sudo update-ca-certificates
```

**Fedora / RHEL / CentOS / Rocky / AlmaLinux:**

```sh
sudo cp certs/GeoTrustTLSRSACAG1.pem /etc/pki/ca-trust/source/anchors/GeoTrustTLSRSACAG1.pem
sudo update-ca-trust extract
```

**Arch Linux:**

```sh
sudo trust anchor --store certs/GeoTrustTLSRSACAG1.pem
```

#### Windows

In **PowerShell**, install into the **Intermediate Certification Authorities** (`CA`) store for the current user (no admin required) or machine-wide (Administrator):

```powershell
# Current user Intermediate Certification Authorities store
Import-Certificate -FilePath .\certs\GeoTrustTLSRSACAG1.der -CertStoreLocation Cert:\CurrentUser\CA

# Machine-wide Intermediate Certification Authorities store (run as Administrator)
Import-Certificate -FilePath .\certs\GeoTrustTLSRSACAG1.der -CertStoreLocation Cert:\LocalMachine\CA
```

Or via GUI: open `certs\GeoTrustTLSRSACAG1.der`, click **Install Certificate...**, select **Place all certificates in the following store**, and choose **Intermediate Certification Authorities**.

## Installation

Add `nots` and `tokio` to your `Cargo.toml`:

```toml
[dependencies]
nots = "0.6.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Or run:

```sh
cargo add nots tokio --features tokio/macros,tokio/rt-multi-thread
```

> **Note:** `nots` uses Rust edition `2024` and requires Rust `1.85` or newer.

## Quick Start

Create a `Client` inside an active Tokio runtime and query endpoints concurrently:

```rust,no_run
use nots::{Client, ClientError};

#[tokio::main]
async fn main() -> Result<(), ClientError> {
    let client = Client::new().await?;

    let (status, indices, summary) = tokio::try_join!(
        client.market_open(),
        client.nepse_index(),
        client.market_summary(),
    )?;

    println!("Market open: {} (as of {})", status.is_open, status.as_of);
    println!("Indices returned: {}", indices.len());
    println!("Summary metrics returned: {}", summary.len());

    Ok(())
}
```

`Client::clone()` shares the same session lock, authentication gate, cached Wasm module, and HTTPS connection pool, so clones can be passed freely across spawned tasks.

## Downloading Data

The download helpers create the destination directory when needed and write pretty-printed JSON files named `<business_date>.json`:

```rust,no_run
use nots::{Client, ClientError};

#[tokio::main]
async fn main() -> Result<(), ClientError> {
    let client = Client::new().await?;

    client.download_today_prices("data/prices").await?;
    client.download_today_prices_date("2026-12-02", "data/prices").await?;
    client.download_today_floorsheet("data/floorsheet").await?;
    client.download_today_margin_trades("data/margin_trades").await?;
    client.download_margin_trades_date("2026-12-08", "data/margin_trades").await?;
    client.download_today_index_history("data/indices").await?;

    // Download historical data into date-named JSON files.
    client.download_price_history("data/prices").await?;
    client.download_margin_trades_history("data/margin_trades").await?;
    client.download_index_history("data/indices").await?;

    Ok(())
}
```

- **Prices (`download_today_prices`, `download_today_prices_date`):** Uses the `business_date` from the first returned record, or falls back to the current local date (`download_today_prices`) or requested `date` (`download_today_prices_date`) when the response is empty.
- **Floorsheet (`download_today_floorsheet`):** Sorts all fetched trades by `trade_time` and saves under the `business_date` from the first trade. If the response is empty, no file is written because no business date is available.
- **Margin Trades (`download_today_margin_trades`, `download_margin_trades_date`, `download_margin_trades_history`):** Fetches all pages for each date and saves `<business_date>.json` (falling back to the current local date or requested `date` when empty).
- **Index History (`download_today_index_history`, `download_index_history`):** Discovers all main and sector indices via `nepse_index()` and `sector_index()`, fetches their latest or full paginated history, groups records by `business_date`, and saves `<business_date>.json` sorted by `exchange_index_id`.

## API Overview

### Market & Indices

| Method | Return Type | Description |
| :--- | :--- | :--- |
| `market_open()` | `MarketOpen` | Current market-open status and timestamp |
| `nepse_index()` | `IndexSnapshotResponse` | Latest NEPSE index snapshots |
| `sector_index()` | `SectorIndexResponse` | Current sector index snapshots |
| `index_graph(index_id)` | `IndexGraphResponse` | Intraday graph points for a main index or sub-index |
| `index_history(index_id, page, size)` | `IndexHistoryResponse` | Paginated historical records for a main index or sub-index |
| `download_today_index_history(directory)` | `()` | Fetches the latest history across all indices and saves `<date>.json` |
| `download_index_history(directory)` | `()` | Fetches full history across all indices and saves one `<date>.json` per business date |
| `market_summary()` | `MarketSummaryResponse` | Current aggregate market metrics |
| `sector_summary(business_date)` | `SectorSummaryResponse` | Sector summaries (optional `YYYY-MM-DD` filter) |
| `market_summary_history()` | `MarketSummaryHistoryResponse` | Historical daily market summaries |

### Rankings

| Method | Return Type | Description |
| :--- | :--- | :--- |
| `top_turnover(include_all)` | `TopTurnoverResponse` | Top securities by traded value |
| `top_volume(include_all)` | `TopVolumeResponse` | Top securities by traded share volume |
| `top_transaction(include_all)` | `TopTransactionResponse` | Top securities by transaction count |
| `top_gainers(include_all)` | `TopGainersResponse` | Top price gainers |
| `top_losers(include_all)` | `TopLosersResponse` | Top price losers |

### Securities & Order Book

| Method | Return Type | Description |
| :--- | :--- | :--- |
| `securities(non_delisted, non_promoter)` | `SecurityListResponse` | Listed securities filtered by delisted/promoter status |
| `security_details(security_id)` | `SecurityDetails` | Descriptive metadata and market statistics for one security |
| `daily_trade_statistics(index_id)` | `DailyTradeStatsResponse` | Daily trade statistics for securities in an index or sub-index |
| `market_depth(alternate_order_book, security_id)` | `MarketDepthResponse` | Bid/ask order book (`marketdepth` or `marketdepth-ol`) |

### Notices & News

| Method | Return Type | Description |
| :--- | :--- | :--- |
| `notices()` | `NoticeResponse` | Public exchange website notices |
| `news_disclosures()` | `NewsResponse` | Exchange messages and company disclosures |
| `press_releases(page)` | `PressReleaseResponse` | Paginated press releases (zero-based `page`) |
| `download_press_release_attachment(source, attachment_reference)` | `Option<Vec<u8>>` | Downloads attachments for `"WEB"` or `"NOTS"` sources |

### Daily Prices & Floorsheet

| Method | Return Type | Description |
| :--- | :--- | :--- |
| `daily_prices_page(page, size, security_id, business_date)` | `PageResponse<DailyPrice>` | Single page of daily prices with optional filters |
| `download_today_prices(directory)` | `()` | Fetches all pages for today's prices and saves `<date>.json` |
| `download_today_prices_date(date, directory)` | `()` | Fetches all pages for `YYYY-MM-DD` and saves `<date>.json` |
| `download_price_history(directory)` | `()` | Walks backward saving daily price files until 20 empty days |
| `floorsheet_page(options)` | `FloorsheetResponse` | Single page of floorsheet trades using `FloorsheetOptions` |
| `download_today_floorsheet(directory)` | `()` | Fetches all pages for today's floorsheet and saves `<date>.json` |

### Margin Trading

| Method | Return Type | Description |
| :--- | :--- | :--- |
| `margin_trades_report(page, size, business_date)` | `MarginTradesReportResponse` | Paginated margin trades report with optional `YYYY-MM-DD` filter |
| `download_today_margin_trades(directory)` | `()` | Fetches all pages for today's margin trades and saves `<date>.json` |
| `download_margin_trades_date(date, directory)` | `()` | Fetches all pages for `YYYY-MM-DD` and saves `<date>.json` |
| `download_margin_trades_history(directory)` | `()` | Walks backward saving margin trade files until 20 empty days |

## Error Handling

All public fallible operations return `Result<_, ClientError>`:

| Variant | Meaning |
| :--- | :--- |
| `HttpError(reqkit::HttpError)` | HTTPS transport, TLS, timeout, status, or response decoding error |
| `UserAgentError(ua::AgentError)` | Cross-platform User-Agent generation error |
| `PersistError(persistx::PersistError)` | Session state load/save error |
| `Unauthorized` | Authentication or refresh rejected by the server (`401`) |
| `Wasm(WasmError)` | WebAssembly download, compilation, instantiation, or export invocation error |
| `EmptyResponseBody` | Server returned HTTP `2xx` with an empty body when JSON was expected |
| `MissingRefreshToken` | Session refresh attempted without a stored refresh token |
| `Json(serde_json::Error)` | JSON deserialization or pretty-serialization failure |
| `Io(std::io::Error)` | Local directory creation or file write error |
| `Date(DateError)` | Business-date parsing or calendar arithmetic error |
| `TaskJoin(tokio::task::JoinError)` | Spawned concurrent page-fetch task failed to join |
| `InvalidVerificationSeed(i64)` | Server's market status ID was outside the supported verification seed table |

## Tests

Run the offline unit test suite with:

```sh
cargo test --lib
```

Local live integration tests under `tests/` and downloaded snapshots under `data/` are gitignored and excluded from published crates.

## License

This project is an independent educational and research tool and is not affiliated with NEPSE.

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or http://www.apache.org/licenses/LICENSE-2.0)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or http://opensource.org/licenses/MIT)

at your option.
