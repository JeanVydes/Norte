//! The shared cursor parameter of the paginated list methods.

use serde::{Deserialize, Serialize};

/// The shared `{ cursor }` parameter of the paginated list methods.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PaginatedParams {
    /// The cursor returned by the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}
