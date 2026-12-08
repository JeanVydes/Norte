//! What a wire adapter exposes, as one contract instead of six shapes.
//!
//! Each adapter maps a neutral request onto its vendor's body and a vendor
//! stream back onto neutral events. The mapping differs; the surface does not.
//! A host that audits a request, or decodes a stream it opened itself, can do
//! it through this trait without knowing which vendor it holds.
//!
//! It is separate from [`Model`](norte_core::Model) because it names this
//! crate's types ([`VendorProfile`] and the framed stream of
//! [`WireAdapter::WireStream`]), and `norte-core` cannot depend on
//! `norte-http`.
//!
//! An adapter has no inherent surface of its own: everything it offers is here,
//! so two adapters are used the same way. Only the bodies differ.

use std::pin::Pin;
use std::sync::Arc;

use norte_core::model_catalog::ModelPage;
use norte_core::{ContinuityAdapter, ModelRef, ModelRequest, ModelStream, Result};
use serde_json::Value;

use crate::port::HttpTransport;
use crate::quirk::{Quirk, Quirks};

use crate::vendor::VendorProfile;

/// The surface every wire adapter has.
pub trait WireAdapter: Sized {
    /// Whether this wire knows how to apply `quirk`.
    ///
    /// It is an associated function, not a method, because it is a property of
    /// the wire: a host can check its profile against it before building
    /// anything. It is a predicate rather than a list because a quirk carries
    /// data (the field a wire spells the output limit with, the map that
    /// renames its usage counters) and support is a property of the variant,
    /// not of one particular value of it.
    fn supports(quirk: &Quirk) -> bool;

    /// What an adapter needs to be built, which is the port's own: a
    /// generation adapter is built from [`norte_core::Capabilities`], an
    /// embedding one from [`norte_core::EmbeddingCapabilities`].
    type Capabilities;

    /// The framed stream this wire decodes, which is the framing's own: `SSE`
    /// for a text wire, the AWS `EventStream` for a binary one. The framing is
    /// not part of the wire's semantics, so it is a parameter of the contract
    /// rather than a variant an adapter matches on.
    type WireStream;

    /// Builds the adapter for `reference`, sending through `profile`.
    ///
    /// There is no default: what an adapter needs to be built is the
    /// adapter's own, and the associated type says which.
    ///
    /// # Errors
    ///
    /// Returns an error when the wire family name is invalid, when the profile
    /// declares a quirk this adapter cannot apply, or when the target's default
    /// transport cannot be built.
    fn new(
        reference: ModelRef,
        profile: VendorProfile,
        capabilities: Self::Capabilities,
    ) -> Result<Self>;

    /// The vendor profile this adapter sends to.
    fn profile(&self) -> &VendorProfile;

    /// The transport it sends through, which a host may replace.
    fn transport(&self) -> &Arc<dyn HttpTransport>;

    /// Replaces the transport in place.
    fn set_transport(&mut self, transport: Arc<dyn HttpTransport>);

    /// The quirks this adapter can apply, so a profile that declares another
    /// one is refused before a request is built.
    fn supported_quirks(&self) -> fn(&Quirk) -> bool {
        Self::supports
    }

    /// Replaces the transport, and answers with the adapter.
    #[must_use]
    fn with_transport(mut self, transport: Arc<dyn HttpTransport>) -> Self {
        self.set_transport(transport);
        self
    }

    /// Sends through `client` instead of the default transport.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    fn with_client(self, client: crate::HttpClient) -> Self {
        self.with_transport(Arc::new(client))
    }

    /// The exact body this adapter would send for `request`, with `quirks`
    /// applied as if the profile declared them.
    ///
    /// This is the primitive: a wire decides for itself which of its fields a
    /// quirk changes, and a wire with none ignores the argument (its profile
    /// could not declare one anyway, since it is validated at construction).
    /// [`Self::request_body`] is this with the profile's own quirks.
    ///
    /// # Errors
    ///
    /// Returns a codec error when a part cannot be expressed on this wire, and
    /// a capability error when the model or the quirks do not allow what the
    /// request asks for.
    fn request_body_with_quirks(&self, request: &ModelRequest, quirks: &Quirks) -> Result<Value>;

    /// The exact body this adapter would send for `request`, with the profile's
    /// own quirks applied.
    ///
    /// # Errors
    ///
    /// Returns what [`Self::request_body_with_quirks`] returns.
    fn request_body(&self, request: &ModelRequest) -> Result<Value> {
        self.request_body_with_quirks(request, self.profile().quirks())
    }

    /// The continuity this adapter interprets, which is what turns a vendor's
    /// opaque fragments into neutral ones.
    fn continuity(&self) -> &dyn ContinuityAdapter;

    /// Maps an opened vendor stream into neutral events.
    ///
    /// What it does is the wire's own: only its crate knows how the vendor
    /// spells an event, so there is no default here.
    fn decode_stream(&self, stream: Self::WireStream) -> ModelStream;

    /// The models the vendor offers, for discovery.
    ///
    /// It goes through the profile's `models` endpoint, so every wire answers
    /// it the same way: what a vendor reports about a model is kept verbatim in
    /// [`ModelInfo`](norte_core::model_catalog::ModelInfo).
    ///
    /// # Errors
    ///
    /// Returns a capability error when the profile declares no `models`
    /// endpoint, and whatever the transport returns.
    fn list_models(
        &self,
        cursor: Option<&str>,
    ) -> Pin<Box<dyn Future<Output = Result<ModelPage>> + Send + '_>> {
        let transport = Arc::clone(self.transport());
        let profile = self.profile().clone();
        let cursor = cursor.map(ToOwned::to_owned);
        Box::pin(async move {
            crate::ported::list_models(transport.as_ref(), &profile, cursor.as_deref()).await
        })
    }

    /// The transport to use when the host installed none: the target's
    /// default, or the error a target without one gives.
    ///
    /// # Errors
    ///
    /// Returns the default transport's own error.
    fn default_transport() -> Result<Arc<dyn HttpTransport>> {
        crate::default::default_transport()
    }
}
