//! Materializing a validated service profile.
use super::VendorProfileBuilder;
use super::validation::{
    auth_matches, has_duplicate_quirk_variant, normalize_headers, validate_auth, validate_base_url,
    validate_relative_route,
};
use crate::auth::AuthScheme;
use crate::vendor::VendorProfile;
use norte_core::{Error, Result};

impl VendorProfileBuilder {
    /// Validates the complete service profile before it can be used for requests.
    ///
    /// # Errors
    /// Returns an input error for missing or invalid identifiers, URL, routes, headers,
    /// authentication, preset compatibility, or duplicated quirks.
    pub fn build(self) -> Result<VendorProfile> {
        if let Some(error) = self.pending_error {
            return Err(Error::InvalidInput(error));
        }
        let provider = self
            .provider
            .ok_or_else(|| Error::InvalidInput("vendor profile requires a provider id".into()))?
            .map_err(Error::InvalidInput)?;
        let wire = self
            .wire
            .ok_or_else(|| Error::InvalidInput("vendor profile requires a wire family".into()))?
            .map_err(Error::InvalidInput)?;
        let base_url = self
            .base_url
            .ok_or_else(|| Error::InvalidInput("vendor profile requires a base URL".into()))?
            .map_err(Error::InvalidInput)?;
        validate_base_url(&base_url)?;
        for (endpoint, path) in &self.endpoints {
            validate_relative_route(*endpoint, path)?;
        }
        if let Some(requirements) = &self.auth_requirements {
            for requirement in requirements {
                requirement
                    .validate()
                    .map_err(|error| Error::InvalidInput(error.to_owned()))?;
            }
        }
        validate_auth(
            self.auth.as_ref().unwrap_or(&AuthScheme::None),
            &self.headers,
            &self.endpoints,
        )?;
        if self.duplicate_quirk || has_duplicate_quirk_variant(&self.quirks) {
            return Err(Error::InvalidInput("duplicate profile quirk".into()));
        }
        let auth = self.auth.unwrap_or_default();
        if let Some(requirements) = &self.auth_requirements {
            if !requirements.is_empty()
                && !requirements
                    .iter()
                    .any(|requirement| auth_matches(requirement, &auth))
            {
                return Err(Error::InvalidInput(
                    "selected authentication is not advertised by the preset".into(),
                ));
            }
        }
        Ok(VendorProfile {
            provider,
            wire,
            base_url,
            endpoints: self.endpoints,
            auth,
            headers: normalize_headers(self.headers)?,
            quirks: self.quirks,
            auth_requirements: self.auth_requirements,
        })
    }
}
