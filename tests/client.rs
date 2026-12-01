use nots::Client;
use std::{error::Error, time::Duration};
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
