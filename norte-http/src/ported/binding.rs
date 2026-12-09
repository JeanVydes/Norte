//! Model binding and bounded JSON transport for host-configured operations.
use crate::{
    Body, Endpoint, HttpMethod, HttpRequest, HttpTransport, VendorProfile, ported::PortedClient,
};
use norte_core::{Error, ModelRef, Result, domain::media::UrlSource};

use std::{num::NonZeroUsize, sync::Arc};

/// Host-owned model/endpoint credentials, HTTP port and aggregate encoded request budget.
/// Use separate bindings when operations have different profiles or memory budgets.
pub struct JsonBinding {
    model: ModelRef,
    profile: VendorProfile,
    client: PortedClient,
    bytes: usize,
}
impl JsonBinding {
    /// The validated model identity.
    #[must_use]
    pub fn reference(&self) -> &ModelRef {
        &self.model
    }
    /// Aggregate encoded request budget in bytes.
    #[must_use]
    pub fn byte_limit(&self) -> usize {
        self.bytes
    }

    /// Bind a model to an authenticated profile, injected transport and encoded-body size limit.
    ///
    /// # Errors
    /// Rejects cross-provider models. The concrete operation validates its applicable quirks when bound.
    pub fn new(
        model: ModelRef,
        profile: VendorProfile,
        http: Arc<dyn HttpTransport>,
        bytes: NonZeroUsize,
    ) -> Result<Self> {
        if profile.provider != model.provider {
            return Err(Error::InvalidInput(
                "bound model belongs to another provider".into(),
            ));
        }
        Ok(Self {
            model,
            profile,
            client: PortedClient::new(http),
            bytes: bytes.get(),
        })
    }
    /// Check that the configured profile resolves the requested operation for this model.
    ///
    /// # Errors
    /// Fails if this profile has no route for the operation on the bound model.
    pub fn check(&self, endpoint: Endpoint) -> Result<()> {
        self.check_with(endpoint, |_| false)
    }
    /// Bind a route whose wire explicitly implements some profile deviations.
    ///
    /// # Errors
    /// Fails for a missing route or an unsupported quirk.
    pub fn check_with(
        &self,
        endpoint: Endpoint,
        supports: impl Fn(&crate::Quirk) -> bool,
    ) -> Result<()> {
        self.profile.validate_quirks(supports)?;
        self.profile.endpoint_for(&self.model, endpoint).map(drop)
    }
    /// Host-declared wire deviations, without exposing credentials.
    #[must_use]
    pub fn quirks(&self) -> &crate::Quirks {
        &self.profile.quirks
    }
    /// Report an unsupported operation for this bound provider identity.
    #[must_use]
    pub fn unsupported(&self, what: &str) -> Error {
        Error::Unsupported {
            what: what.into(),
            provider: self.model.provider.clone(),
        }
    }
    /// Reject a byte count above the applicable budget before buffering.
    ///
    /// # Errors
    /// Returns a limit error when the byte count exceeds the budget.
    pub fn bound(&self, n: usize) -> Result<()> {
        bound(n, self.bytes)
    }
    /// Encode a remote HTTP(S) reference or inline data URL under the binding's byte limit.
    /// The wire selects source forms and MIME types. `prior_bytes` is the aggregate
    /// payload already retained; the reference must fit in the remaining space.
    ///
    /// # Errors
    /// Rejects non-HTTP(S) remote URLs, credentials in URLs, or encoded values
    /// exceeding the budget, before allocating the output string.
    pub fn reference_url(&self, source: UrlSource<'_>, prior_bytes: usize) -> Result<String> {
        match source {
            UrlSource::Inline(mime, bytes) => {
                let encoded = bytes.len().div_ceil(3).saturating_mul(4);
                self.bound(
                    prior_bytes
                        .saturating_add("data:;base64,".len())
                        .saturating_add(mime.as_str().len())
                        .saturating_add(encoded),
                )?;
                Ok(norte_core::wire::data_url(mime.as_str(), bytes))
            }
            UrlSource::Remote(value) => {
                self.bound(prior_bytes.saturating_add(value.len()))?;
                let valid = url::Url::parse(value).is_ok_and(|url| {
                    matches!(url.scheme(), "http" | "https")
                        && url.host_str().is_some()
                        && url.username().is_empty()
                        && url.password().is_none()
                });
                if !valid {
                    return Err(Error::InvalidInput(
                        "expected an HTTP(S) URL without credentials".into(),
                    ));
                }
                Ok(value.to_owned())
            }
        }
    }
    /// Send a bounded native JSON request through the host HTTP port.
    ///
    /// # Errors
    /// Propagates serialization, transport, response decoding, profile, and HTTP status errors.
    pub async fn post<I: serde::Serialize, O: serde::de::DeserializeOwned>(
        &self,
        endpoint: Endpoint,
        body: &I,
        limit: usize,
    ) -> Result<O> {
        let path = self.profile.endpoint_for(&self.model, endpoint)?;
        let limit = limit.min(self.bytes);
        let bytes = norte_core::wire::encode_json_bounded(body, limit, "encoded request bytes")?;
        let req = HttpRequest::on(&self.profile, HttpMethod::Post, &path)?.with_body(Body::Bytes {
            content_type: "application/json".into(),
            bytes: bytes.into(),
        });
        self.client.send_dto(req).await
    }
}
fn limit_error(limit: usize) -> Error {
    Error::LimitExceeded {
        what: "encoded request bytes".into(),
        limit,
    }
}
/// Reject a byte count above the applicable budget before buffering.
///
/// # Errors
/// Returns a limit error when the byte count exceeds the budget.
pub fn bound(n: usize, limit: usize) -> Result<()> {
    if n > limit {
        Err(limit_error(limit))
    } else {
        Ok(())
    }
}
