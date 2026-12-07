//! The byte budgets of one stream: per part, for the whole answer, and for
//! the continuity tokens it carries.

use super::{Error, Result};

pub(super) fn check_growth(
    current: usize,
    additional: usize,
    limit: usize,
    what: &str,
) -> Result<usize> {
    let grown = current
        .checked_add(additional)
        .ok_or_else(|| Error::LimitExceeded {
            what: what.to_owned(),
            limit,
        })?;
    if grown > limit {
        return Err(Error::LimitExceeded {
            what: what.to_owned(),
            limit,
        });
    }
    Ok(grown)
}
