//! Native reranking through an explicitly bound wire and host-owned profile.
//! A protocol never selects a model, provider or credential by name.
use crate::{Endpoint, ModelBinding, ported::binding::JsonBinding};
use norte_core::rerank::{RankLimits, RerankRequest, RerankResponse, Reranker};
use norte_core::{Error, ModelRef, Result, WireFamily};

/// Canonical, profile-authenticated exchange available to a ranking protocol.
/// No absolute destination or replacement credential can be supplied by a decoder.
pub struct RankExchange(JsonBinding);
impl RankExchange {
    /// Bound provider and model, including host-defined identifiers.
    #[must_use]
    pub fn model(&self) -> &ModelRef {
        self.0.reference()
    }
    /// Profile-declared wire deviations, never credentials or origin replacement.
    #[must_use]
    pub fn quirks(&self) -> &crate::Quirks {
        self.0.quirks()
    }
    /// Post a wire object to the bound reranking endpoint.
    ///
    /// # Errors
    /// Reports preparation, transport, HTTP status and decoding errors.
    pub async fn post<I: serde::Serialize, O: serde::de::DeserializeOwned>(
        &self,
        body: &I,
    ) -> Result<O> {
        self.0
            .post(Endpoint::Rerank, body, self.0.byte_limit())
            .await
    }
}
/// Open wire strategy for deployments using the canonical HTTP port. A non-HTTP
/// implementation can implement the neutral core Reranker trait directly.
#[async_trait::async_trait]
pub trait RankingProtocol: Send + Sync {
    /// Whether this protocol implements `family`.
    ///
    /// Profile-driven protocols may support any host-declared family and can
    /// keep the default. Protocols with a fixed native family should override
    /// this so a mismatched codec cannot be bound silently. An implementation
    /// may accept several families when they share its request and response
    /// contract.
    #[must_use]
    fn supports_wire_family(&self, _: &WireFamily) -> bool {
        true
    }

    /// Whether this protocol implements the specified profile deviation.
    fn supports_quirk(&self, _: &crate::Quirk) -> bool {
        false
    }
    /// Execute one ranking operation, preserving original document identities.
    ///
    /// # Errors
    /// Reports unsupported input, invalid wire data or exchange failures.
    async fn rank(
        &self,
        exchange: &RankExchange,
        request: &RerankRequest,
    ) -> Result<RerankResponse>;
}
/// An HTTP implementation of the neutral ranking port. The protocol is injected,
/// not inferred from the profile's provider, origin, model, or credential.
pub struct HttpReranker {
    exchange: RankExchange,
    protocol: Box<dyn RankingProtocol>,
    limits: RankLimits,
}
impl HttpReranker {
    /// Bind a profile and model to an open wire implementation.
    ///
    /// # Errors
    /// Refuses crossed provider namespaces, undeclared endpoints and unhandled quirks.
    pub fn new(
        binding: ModelBinding,
        protocol: impl RankingProtocol + 'static,
        limits: RankLimits,
    ) -> Result<Self> {
        if !protocol.supports_wire_family(binding.profile().wire()) {
            return Err(Error::InvalidInput(format!(
                "ranking protocol does not implement wire family {}",
                binding.profile().wire()
            )));
        }
        // Independently bound encoded overhead: raw text may need six JSON bytes per source
        // byte, and Bedrock adds a fixed per-document wrapper. Never reserve this budget eagerly.
        let bytes = limits
            .input_bytes
            .get()
            .saturating_mul(6)
            .saturating_add(limits.documents.get().saturating_mul(256))
            .saturating_add(4096);
        let shared = JsonBinding::new(
            binding,
            std::num::NonZeroUsize::new(bytes)
                .ok_or_else(|| Error::InvalidInput("empty rank budget".into()))?,
        );
        shared.check_with(Endpoint::Rerank, |q| protocol.supports_quirk(q))?;
        Ok(Self {
            exchange: RankExchange(shared),
            protocol: Box::new(protocol),
            limits,
        })
    }
}
#[async_trait::async_trait]
impl Reranker for HttpReranker {
    fn reference(&self) -> &ModelRef {
        self.exchange.model()
    }
    async fn rerank(&self, request: RerankRequest) -> Result<RerankResponse> {
        self.limits.check(&request)?;
        self.protocol.rank(&self.exchange, &request).await
    }
}
