//! Margin trading report endpoints.

use crate::{Client, ClientError, api::build_query, models::margin::MarginTradesReportResponse};

/// Builds the margin trades report path with optional pagination parameters.
fn margin_trades_report_path(page: Option<u32>, size: Option<u32>) -> String {
    let page = page.map(|page| page.to_string());
    let size = size.map(|size| size.to_string());
    let query = build_query(&[("page", page.as_deref()), ("size", size.as_deref())]);

    if query.is_empty() {
        "/api/margin/trades-report".to_owned()
    } else {
        format!("/api/margin/trades-report?{query}")
    }
}

impl Client {
    /// Returns one page of the margin trades report.
    ///
    /// `page` is zero-based when supplied.
    pub async fn margin_trades_report(
        &self,
        page: Option<u32>,
        size: Option<u32>,
    ) -> Result<MarginTradesReportResponse, ClientError> {
        self.get(
            &margin_trades_report_path(page, size),
            Some("/margin-trades"),
        )
        .await
    }
}
