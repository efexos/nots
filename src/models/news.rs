//! Exchange notices, company disclosures, and press-release response models.

use serde::{Deserialize, Deserializer, Serialize};

use crate::models::pagination::PageResponse;

/// Deserializes JSON `null` string fields into an empty `String`.
fn deserialize_nullable_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

/// Exchange notice, including optional attachment and type metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// Notice identifier.
    pub id: u64,
    /// Notice title.
    pub notice_heading: String,
    /// Notice content supplied by the exchange.
    pub notice_body: String,
    /// Optional expiry date.
    pub notice_expiry_date: Option<String>,
    /// Optional attachment path.
    pub notice_file_path: Option<String>,
    /// Whether the notice is featured.
    pub feature: bool,
    /// Optional notice type information.
    #[serde(default)]
    pub notice_type_id: Option<NoticeType>,
    /// Whether the notice is published on the website.
    pub publish_to_website: bool,
    /// Optional source identifier.
    pub source: Option<String>,
    /// Optional modification timestamp.
    #[serde(default)]
    pub modified_date: Option<String>,
}

/// Notice category metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeType {
    /// Notice type identifier.
    pub id: u64,
    /// Service-defined active/inactive status.
    pub active_status: String,
    /// Human-readable notice category.
    pub notice_type: String,
}

/// Notices returned by the public notices endpoint.
pub type NoticeResponse = Vec<Notice>;

/// Exchange message included in disclosure responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExchangeMessage {
    /// Message identifier.
    pub id: u64,
    /// Message content.
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub message_body: String,
    /// Message title.
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub message_title: String,
    /// Optional encrypted attachment identifier.
    pub encrypted_id: Option<String>,
    /// Optional expiry date.
    pub expiry_date: Option<String>,
    /// Optional attachment path.
    pub file_path: Option<String>,
    /// Optional remarks from the exchange.
    pub remarks: Option<String>,
    /// Date the message was added.
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub added_date: String,
    /// Optional approval date.
    pub approved_date: Option<String>,
}

/// Exchange messages returned by the disclosure endpoint.
pub type ExchangeMessagesResponse = Vec<ExchangeMessage>;

/// Company disclosure/news entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanyNews {
    /// News entry identifier.
    pub id: u64,
    /// Documents attached to the entry; defaults to an empty list when omitted.
    #[serde(default)]
    pub application_document_details_list: Vec<ApplicationDocument>,
    /// Headline text.
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub news_headline: String,
    /// News content.
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub news_body: String,
    /// Date the entry was added.
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub added_date: String,
    /// Source label.
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub news_source: String,
    /// Last modification date.
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub modified_date: String,
    /// Optional approval date.
    pub approved_date: Option<String>,
}

/// Document metadata attached to a company disclosure.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationDocument {
    /// Document identifier.
    pub id: u64,
    /// Service-defined active/inactive status.
    pub active_status: String,
    /// Application identifier associated with the document.
    pub application: u64,
    /// Document type identifier.
    pub document_type: u64,
    /// Submission date.
    pub submitted_date: String,
    /// Service path for the document.
    pub file_path: String,
    /// Encrypted identifier used for fetching the document.
    pub encrypted_id: String,
}

/// Company news entries returned by the disclosure endpoint.
pub type CompanyNewsResponse = Vec<CompanyNews>;

/// Combined exchange-message and company-news response.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsResponse {
    /// Messages published by the exchange.
    pub exchange_messages: ExchangeMessagesResponse,
    /// News and disclosures published by companies.
    pub company_news: CompanyNewsResponse,
}

/// Press release record returned in a paginated response.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PressRelease {
    /// Release title.
    pub notice_heading: String,
    /// Release body.
    pub notice_body: String,
    /// Date the release was added.
    pub added_date: String,
    /// Optional attachment path.
    pub notice_file_path: Option<String>,
    /// Source identifier used when requesting attachments.
    pub sources: String,
    /// Release identifier.
    pub id: u64,
    /// Optional approval date.
    pub approved_date: Option<String>,
}

/// Paginated press release response.
pub type PressReleaseResponse = PageResponse<Vec<PressRelease>>;
