// Live integration tests targeting `nepalstock.com`.
//
// These tests require active network access and a trusted intermediate CA certificate
// (`certs/GeoTrustTLSRSACAG1.pem` / `.der`) on platforms that do not fetch missing
// intermediates automatically. Download tests write JSON output into the local
// gitignored `data/` directory.

use nots::Client;
use std::{
    error::Error,
    time::{Duration, Instant},
};
use tracing_subscriber::EnvFilter;

const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("client=info,nots=debug"));
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_test_writer()
        .finish();

    let _ = tracing::subscriber::set_global_default(subscriber);
}

async fn client_for_download() -> Result<Client, Box<dyn Error>> {
    tracing::info!("initializing NEPSE client");
    let client = Client::new().await?;
    tracing::info!("NEPSE client initialized");
    Ok(client)
}

#[tokio::test]
async fn news_disclosures() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    tracing::info!("fetching exchange messages and company disclosures");
    let started = std::time::Instant::now();
    let response = tokio::time::timeout(DOWNLOAD_TIMEOUT, client.news_disclosures()).await??;

    let exchange_message_count = response.exchange_messages.len();
    let company_news_count = response.company_news.len();
    tracing::info!(
        exchange_message_count,
        company_news_count,
        elapsed_seconds = started.elapsed().as_secs_f64(),
        "news disclosures fetched"
    );
    tracing::debug!(?response, "news disclosures response");

    Ok(())
}

#[tokio::test]
async fn download_todays_price_date() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    tracing::info!(directory = "data/prices", "starting daily-price download");
    let started = std::time::Instant::now();
    tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        client.download_today_prices_date("2026-12-02", "data/prices"),
    )
    .await??;
    tracing::info!(
        elapsed_seconds = started.elapsed().as_secs_f64(),
        "daily-price download completed"
    );

    Ok(())
}

#[tokio::test]
async fn download_todays_prices() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    tracing::info!(directory = "data/prices", "starting daily-price download");
    let started = std::time::Instant::now();
    tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        client.download_today_prices("data/prices"),
    )
    .await??;
    tracing::info!(
        elapsed_seconds = started.elapsed().as_secs_f64(),
        "daily-price download completed"
    );

    Ok(())
}

#[tokio::test]
async fn download_todays_floorsheet() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    tracing::info!(
        directory = "data/floorsheet",
        "starting floorsheet download"
    );
    let started = std::time::Instant::now();
    tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        client.download_today_floorsheet("data/floorsheet"),
    )
    .await??;
    tracing::info!(
        elapsed_seconds = started.elapsed().as_secs_f64(),
        "floorsheet download completed"
    );

    Ok(())
}

#[tokio::test]
async fn view_market_depth() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    tracing::info!("fetching securities list");
    let securities_started = Instant::now();
    let securities = client.securities(false, Some(false)).await?;
    tracing::info!(
        security_count = securities.len(),
        elapsed_ms = securities_started.elapsed().as_millis(),
        "securities list fetched"
    );

    let Some(stock) = securities
        .iter()
        .find(|security| security.symbol == "SAPIL")
    else {
        tracing::error!(symbol = "SAPIL", "security not found in exchange listing");
        return Err("SAPIL not found in securities".into());
    };
    tracing::info!(symbol = %stock.symbol, security_id = stock.id, "selected security");

    let details_started = Instant::now();
    let details = client.security_details(stock.id).await?;
    tracing::info!(
        security_id = stock.id,
        ltp = %details.security_mcs_data.last_traded_price,
        elapsed_ms = details_started.elapsed().as_millis(),
        "security details fetched"
    );
    tracing::debug!(
        security_id = stock.id,
        ?details,
        "security details response"
    );

    tracing::info!(
        security_id = stock.id,
        symbol = %stock.symbol,
        alternate_order_book = false,
        "requesting market depth"
    );
    let depth_started = Instant::now();
    let market_depth =
        match tokio::time::timeout(DOWNLOAD_TIMEOUT, client.market_depth(false, stock.id)).await {
            Ok(Ok(depth)) => depth,
            Ok(Err(error)) => {
                tracing::error!(
                    security_id = stock.id,
                    elapsed_ms = depth_started.elapsed().as_millis(),
                    error = %error,
                    "market depth request failed"
                );
                return Err(error.into());
            }
            Err(error) => {
                tracing::error!(
                    security_id = stock.id,
                    timeout_seconds = DOWNLOAD_TIMEOUT.as_secs(),
                    elapsed_ms = depth_started.elapsed().as_millis(),
                    error = %error,
                    "market depth request timed out"
                );
                return Err(error.into());
            }
        };
    tracing::info!(
        security_id = stock.id,
        bid_levels = market_depth.market_depth.buy_market_depth_list.len(),
        ask_levels = market_depth.market_depth.sell_market_depth_list.len(),
        elapsed_ms = depth_started.elapsed().as_millis(),
        "market depth fetched"
    );
    tracing::debug!(
        security_id = stock.id,
        ?market_depth,
        "market depth response"
    );

    Ok(())
}

#[tokio::test]
async fn index_graph() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    let index_id = 58;
    tracing::info!(index_id, "fetching index graph");
    let started = Instant::now();
    let response = tokio::time::timeout(DOWNLOAD_TIMEOUT, client.index_graph(index_id)).await??;

    tracing::info!(
        index_id,
        point_count = response.len(),
        elapsed_seconds = started.elapsed().as_secs_f64(),
        "index graph fetched"
    );
    tracing::debug!(index_id, ?response, "index graph response");

    Ok(())
}

#[tokio::test]
async fn margin_trades_report() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    tracing::info!("fetching margin trades report");
    let started = Instant::now();
    let response = tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        client.margin_trades_report(None, None, None),
    )
    .await??;

    tracing::info!(
        row_count = response.page.content.len(),
        total_elements = response.page.total_elements,
        total_pages = response.page.total_pages,
        total_amount_invested = response.total_amount_invested,
        elapsed_seconds = started.elapsed().as_secs_f64(),
        "margin trades report fetched"
    );
    tracing::debug!(?response, "margin trades report response");

    Ok(())
}

#[tokio::test]
async fn download_today_margin_trades() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    tracing::info!(
        directory = "data/margin_trades",
        "starting margin trades download"
    );
    let started = Instant::now();
    tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        client.download_today_margin_trades("data/margin_trades"),
    )
    .await??;
    tracing::info!(
        elapsed_seconds = started.elapsed().as_secs_f64(),
        "margin trades download completed"
    );

    Ok(())
}

#[tokio::test]
async fn download_margin_trades_date() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    tracing::info!(
        directory = "data/margin_trades",
        date = "2026-12-08",
        "starting margin trades date download"
    );
    let started = Instant::now();
    tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        client.download_margin_trades_date("2026-12-08", "data/margin_trades"),
    )
    .await??;
    tracing::info!(
        elapsed_seconds = started.elapsed().as_secs_f64(),
        "margin trades date download completed"
    );

    Ok(())
}

#[tokio::test]
async fn download_margin_trades_history() -> Result<(), Box<dyn Error>> {
    init_tracing();
    let client = client_for_download().await?;

    tracing::info!(
        directory = "data/margin_trades",
        "starting margin trades history download"
    );
    let started = Instant::now();
    tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        client.download_margin_trades_history("data/margin_trades"),
    )
    .await??;
    tracing::info!(
        elapsed_seconds = started.elapsed().as_secs_f64(),
        "margin trades history download completed"
    );

    Ok(())
}
