//! How a request's URI is turned into its canonical form.
//!
//! Canonicalization is a policy of the signing configuration, not a property of
//! the service name: `S3` differs from the rest of AWS, and a signer that
//! decided by looking at `service` would encode the next service that differs
//! wrongly without anyone noticing. So the policy is data, with the general
//! AWS rule as its default, and a caller that signs for `S3` says so.

/// The URI canonicalization of one signing configuration.
///
/// The default is the general `SigV4` rule, which is what the AWS SDKs use for
/// every service except the ones that opt out (`S3` among them): normalize the
/// path, then percent-encode every byte of it, including the `%` of an escape
/// that is already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UriCanonicalization {
    /// Whether the path is normalized (dot segments removed) before encoding.
    pub normalize_path: bool,
    /// Whether an already percent-encoded path is encoded again.
    ///
    /// `true` is the general rule: the URL the transport sends is already
    /// encoded once, and the signature covers the encoding of that encoding.
    /// `false` keeps the escapes as they are, which is what a service that
    /// signs the path it received expects.
    pub double_encode: bool,
}

impl Default for UriCanonicalization {
    fn default() -> Self {
        Self {
            normalize_path: true,
            double_encode: true,
        }
    }
}
