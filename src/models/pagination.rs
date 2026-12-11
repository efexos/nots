//! Generic page metadata and sorting representations used by API responses.

use serde::{Deserialize, Serialize};

/// Sorting flags returned by the service's page metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sort {
    /// True when sorting is applied.
    pub sorted: bool,
    /// True when the page is not sorted.
    pub unsorted: bool,
    /// True when the sort definition is empty.
    pub empty: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            sorted: false,
            unsorted: true,
            empty: true,
        }
    }
}

/// Page request metadata returned alongside paginated content.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pageable {
    /// Sorting flags for the page request.
    pub sort: Sort,
    /// Zero-based item offset.
    pub offset: u64,
    /// Zero-based page number.
    pub page_number: u32,
    /// Requested number of items per page.
    pub page_size: u32,
    /// True when pagination is not applied.
    pub unpaged: bool,
    /// True when pagination is applied.
    pub paged: bool,
}

impl Default for Pageable {
    fn default() -> Self {
        Self {
            sort: Sort::default(),
            offset: 0,
            page_number: 0,
            page_size: 0,
            unpaged: true,
            paged: false,
        }
    }
}

/// Generic paginated response envelope used by several endpoints.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageResponse<T> {
    /// Records contained in this page.
    pub content: Vec<T>,
    /// Page request metadata.
    pub pageable: Pageable,
    /// True when this is the final page.
    pub last: bool,
    /// Number of pages available.
    pub total_pages: u32,
    /// Number of records across all pages.
    pub total_elements: u64,
    /// Requested page size.
    pub size: u32,
    /// Zero-based page number.
    pub number: u32,
    /// Sorting metadata for this page.
    pub sort: Sort,
    /// True when this is the first page.
    pub first: bool,
    /// Number of records in this page.
    pub number_of_elements: u32,
    /// True when this page contains no records.
    pub empty: bool,
}

impl<T> Default for PageResponse<T> {
    fn default() -> Self {
        Self {
            content: Vec::new(),
            pageable: Pageable::default(),
            last: true,
            total_pages: 0,
            total_elements: 0,
            size: 0,
            number: 0,
            sort: Sort::default(),
            first: true,
            number_of_elements: 0,
            empty: true,
        }
    }
}

/// Direction used by sortable endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    /// Ascending order.
    Asc,
    /// Descending order.
    Desc,
}

impl SortDirection {
    /// Returns the query-parameter direction string (`"asc"` or `"desc"`).
    pub(crate) fn as_query_value(self) -> &'static str {
        match self {
            Self::Asc => "asc",
            Self::Desc => "desc",
        }
    }
}
