//! Validated service and model composition for HTTP adapters.

use std::fmt::Display;
use std::sync::Arc;

use norte_core::model_catalog::ModelPage;
use norte_core::{Error, ModelId, ModelRef, Result};

use crate::{HttpTransport, VendorProfile};

/// A validated service profile paired with one concrete reusable transport.
#[derive(Clone)]
pub struct ServiceBinding {
    profile: Arc<VendorProfile>,
    transport: Arc<dyn HttpTransport>,
}

/// Builder for service configuration and transport selection.
pub struct ServiceBindingBuilder {
    profile: VendorProfile,
    transport: Option<Arc<dyn HttpTransport>>,
}

/// A service bound to one validated provider-scoped model identity.
#[derive(Clone)]
pub struct ModelBinding {
    service: ServiceBinding,
    reference: ModelRef,
}

impl ServiceBinding {
    /// Starts composition for a structurally validated profile.
    #[must_use]
    pub fn builder(profile: VendorProfile) -> ServiceBindingBuilder {
        ServiceBindingBuilder {
            profile,
            transport: None,
        }
    }

    /// Profile shared by this service and its model bindings.
    #[must_use]
    pub fn profile(&self) -> &VendorProfile {
        &self.profile
    }

    /// Concrete transport shared by this service and its model bindings.
    #[must_use]
    pub fn transport(&self) -> &Arc<dyn HttpTransport> {
        &self.transport
    }

    /// Binds a model identifier using this service's provider identity.
    ///
    /// # Errors
    /// Returns an identifier validation error for an invalid model name.
    pub fn bind_model<M, E>(&self, model: M) -> Result<ModelBinding>
    where
        M: TryInto<ModelId, Error = E>,
        E: Display,
    {
        let model = model
            .try_into()
            .map_err(|error| Error::InvalidInput(format!("model id: {error}")))?;
        self.bind_reference(ModelRef::new(self.profile.provider().clone(), model))
    }

    /// Binds an explicit model reference after checking its provider namespace.
    ///
    /// # Errors
    /// Returns an input error when the reference belongs to another provider.
    pub fn bind_reference(&self, reference: ModelRef) -> Result<ModelBinding> {
        if reference.provider != *self.profile.provider() {
            return Err(Error::InvalidInput(format!(
                "model provider {} does not match service provider {}",
                reference.provider,
                self.profile.provider()
            )));
        }
        Ok(ModelBinding {
            service: self.clone(),
            reference,
        })
    }

    /// Lists provider models without constructing a model-specific adapter.
    ///
    /// # Errors
    /// Returns a capability error when the profile has no discovery route and any
    /// provider or transport error returned by the configured transport.
    pub async fn list_models(&self, cursor: Option<&str>) -> Result<ModelPage> {
        crate::ported::list_models(self.transport.as_ref(), self.profile(), cursor).await
    }
}

impl ServiceBindingBuilder {
    /// Selects a host-provided transport. When supplied, no default client is built.
    #[must_use]
    pub fn transport(mut self, transport: Arc<dyn HttpTransport>) -> Self {
        self.transport = Some(transport);
        self
    }

    /// Finishes the service binding without making a network request.
    ///
    /// # Errors
    /// Returns the default transport construction error when no transport was supplied
    /// and the target has no default transport.
    pub fn build(self) -> Result<ServiceBinding> {
        let transport = match self.transport {
            Some(transport) => transport,
            None => crate::default::default_transport()?,
        };
        Ok(ServiceBinding {
            profile: Arc::new(self.profile),
            transport,
        })
    }
}

impl ModelBinding {
    /// Model identity selected for this adapter.
    #[must_use]
    pub fn reference(&self) -> &ModelRef {
        &self.reference
    }

    /// Service profile shared with sibling model bindings.
    #[must_use]
    pub fn profile(&self) -> &VendorProfile {
        self.service.profile()
    }

    /// Concrete service transport shared with sibling model bindings.
    #[must_use]
    pub fn transport(&self) -> &Arc<dyn HttpTransport> {
        self.service.transport()
    }

    /// The service that owns this model identity.
    #[must_use]
    pub fn service(&self) -> &ServiceBinding {
        &self.service
    }
}
