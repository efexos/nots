# nots

An asynchronous Rust client for Nepal Stock Exchange (NEPSE) market data and notices.

## Features

- Typed methods for market status, indices, rankings, securities, market depth, news, prices, and floorsheets.
- Shared session state across `Client` clones, with initial authentication coordinated so concurrent first requests authenticate once.
- Concurrent requests through the same client; independent endpoint calls borrow the client immutably.
- Paginated price and floorsheet downloads with a bounded number of concurrent page requests.

## Usage

Create the client and call endpoints from an active Tokio runtime:

```rust,no_run
use nots::Client;

async fn read_market() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new().await?;
    let status = client.market_open().await?;

    println!("Market status: {}", status.is_open);
    Ok(())
}
```

Clones share the same session and connection pool, so they can be used for independent concurrent requests without creating separate authentication state.

## Downloading data

The download methods create the destination directory when needed and save JSON files there:

```rust,no_run
use nots::Client;

async fn download_data() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new().await?;
    client.download_today_prices("data/prices").await?;
    client.download_today_floorsheet("data/floorsheet").await?;
    Ok(())
}
```

Price files use the business date from returned records (or the local current date when the result is empty). Floorsheet files use the business date from the returned trades; an empty response does not produce a file because it contains no date.

## Runtime and errors

`Client::new` and endpoint methods are asynchronous and require a Tokio runtime. Public operations return `ClientError`, which distinguishes transport, authentication, decoding, date, and local file-system failures.
