use norte_core::{Error, Result};

use super::VendorProfile;

impl VendorProfile {
    /// Rejects a profile whose declared protocol family does not match an adapter.
    ///
    /// A codec may pass multiple family names when it intentionally implements
    /// compatible protocols. Provider identity and route presence do not imply
    /// that the selected codec can encode the declared wire.
    ///
    /// # Errors
    /// Returns an input error when the profile declares an unsupported family.
    pub fn validate_wire_family(&self, supported: &[&str]) -> Result<()> {
        if supported.is_empty() {
            return Err(Error::InvalidInput(
                "adapter declared no supported wire families".into(),
            ));
        }
        if self.wire.matches_any(supported) {
            return Ok(());
        }
        Err(Error::InvalidInput(format!(
            "wire family `{}` is not supported by this adapter (expected {})",
            self.wire,
            supported
                .iter()
                .map(|family| format!("`{family}`"))
                .collect::<Vec<_>>()
                .join(" or ")
        )))
    }
}
