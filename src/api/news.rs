//! Notices, disclosures, press releases, and their attachments.

use crate::{
    Client, ClientError,
    api::PathQueryBuilder,
    models::news::{NewsResponse, NoticeResponse, PressReleaseResponse},
};

/// Builds the press-release listing path with an optional zero-based `page` parameter.
fn press_release_page_path(page: Option<u32>) -> String {
    let mut qb = PathQueryBuilder::new("/api/nots/news/press-release", 16);
    qb.push_opt_display("page", page);
    qb.finish()
}

impl Client {
    /// Returns notices published on the exchange website.
    pub async fn notices(&self) -> Result<NoticeResponse, ClientError> {
        self.get("/api/web/notice/", Some("/")).await
    }

    /// Returns exchange messages and company disclosures.
    pub async fn news_disclosures(&self) -> Result<NewsResponse, ClientError> {
        self.get("/api/nots/news/companies/disclosure", Some("/"))
            .await
    }

    /// Returns one page of press releases (using a zero-based `page` index when supplied).
    pub async fn press_releases(
        &self,
        page: Option<u32>,
    ) -> Result<PressReleaseResponse, ClientError> {
        let path = press_release_page_path(page);
        self.get(&path, Some("/press-releases")).await
    }

    /// Downloads a press-release attachment from the `"WEB"` or `"NOTS"` source.
    ///
    /// Pass `"WEB"` with the notice file reference or `"NOTS"` with the encrypted attachment
    /// identifier (which is RFC 3986 percent-encoded automatically). Unsupported source
    /// identifiers return `Ok(None)` without issuing a request.
    pub async fn download_press_release_attachment(
        &self,
        source: &str,
        attachment_reference: &str,
    ) -> Result<Option<Vec<u8>>, ClientError> {
        let path = match source {
            "WEB" => format!("/api/nots/news/notice/fetchFiles/{attachment_reference}"),
            "NOTS" => {
                let mut qb = PathQueryBuilder::new(
                    "/api/nots/application/fetchFiles",
                    attachment_reference.len() + 16,
                );
                qb.push_encoded("encryptedId", attachment_reference);
                qb.finish()
            }
            _ => return Ok(None),
        };

        self.bytes(&path, Some("/press-releases")).await.map(Some)
    }
}
