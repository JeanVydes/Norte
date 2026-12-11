//! HTTP header maps that never print their values.
//!
//! A response header may carry a signed upload URL, and a request header may
//! carry a credential, so neither is shown by `Debug`. The transport and the
//! provider-file port both need the type, so it lives here.

use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// A header name, kept lowercase so lookups are case-insensitive.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct HeaderName(String);

impl HeaderName {
    /// Validates and lowercases `name`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when the name is empty or contains a
    /// character outside the HTTP token set.
    pub fn new(name: impl Into<String>) -> Result<Self> {
        let name = name.into();
        let valid = !name.is_empty()
            && name.bytes().all(|byte| {
                byte.is_ascii_alphanumeric()
                    || matches!(
                        byte,
                        b'!' | b'#'
                            | b'$'
                            | b'%'
                            | b'&'
                            | b'\''
                            | b'*'
                            | b'+'
                            | b'-'
                            | b'.'
                            | b'^'
                            | b'_'
                            | b'`'
                            | b'|'
                            | b'~'
                    )
            });
        if valid {
            Ok(Self(name.to_ascii_lowercase()))
        } else {
            Err(Error::InvalidInput(format!("header name: {name}")))
        }
    }

    /// The name, lowercase.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for HeaderName {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> std::result::Result<Self, D::Error> {
        Self::new(String::deserialize(input)?).map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for HeaderName {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("HeaderName")
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed(concat!(module_path!(), "::HeaderName"))
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let pattern = match generator.contract() {
            schemars::generate::Contract::Deserialize => "^[A-Za-z0-9!#$%&'*+.^_\x60|~-]+$",
            _ => "^[a-z0-9!#$%&'*+.^_\x60|~-]+$",
        };
        schemars::json_schema!({ "type": "string", "minLength": 1, "pattern": pattern })
    }
}

impl Display for HeaderName {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Header values by name, with repeats kept in the order they arrived.
///
/// `Debug` prints the names and the count of each, never the values: a header
/// can be a credential or a signed URL, and a value in a log is a leak.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Headers(BTreeMap<HeaderName, Vec<String>>);

impl std::fmt::Debug for Headers {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        // `format_args!` borrows a temporary, so the redacted text is owned.
        // This only allocates when someone actually prints the headers.
        let redacted: BTreeMap<&HeaderName, String> = self
            .0
            .iter()
            .map(|(name, values)| (name, format!("<{} value(s)>", values.len())))
            .collect();
        f.debug_map().entries(redacted).finish()
    }
}

impl Headers {
    /// No headers.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends `value` to `name`, keeping any value already there.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when the name is not a valid header name
    /// or the value carries a control character.
    pub fn append(&mut self, name: impl Into<String>, value: impl Into<String>) -> Result<()> {
        let name = HeaderName::new(name)?;
        let value = value.into();
        if value.bytes().any(|byte| byte == b'\r' || byte == b'\n') {
            return Err(Error::InvalidInput(format!(
                "header {name}: a value cannot span lines"
            )));
        }
        self.0.entry(name).or_default().push(value);
        Ok(())
    }

    /// The first value of `name`, whatever its case.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        let name = HeaderName::new(name).ok()?;
        self.0.get(&name)?.first().map(String::as_str)
    }

    /// Every value of `name`, whatever its case.
    #[must_use]
    pub fn get_all(&self, name: &str) -> &[String] {
        HeaderName::new(name)
            .ok()
            .and_then(|name| self.0.get(&name))
            .map_or(&[], Vec::as_slice)
    }

    /// An iterator over every name and its values.
    pub fn iter(&self) -> impl Iterator<Item = (&HeaderName, &[String])> {
        self.0
            .iter()
            .map(|(name, values)| (name, values.as_slice()))
    }

    /// Removes `name`, whatever its case, and returns its values.
    pub fn remove(&mut self, name: &str) -> Option<Vec<String>> {
        let name = HeaderName::new(name).ok()?;
        self.0.remove(&name)
    }

    /// How many distinct header names it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether it holds no header.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups_ignore_case_and_repeats_are_kept() {
        let mut headers = Headers::new();
        headers
            .append("X-Goog-Upload-URL", "https://upload.test/a")
            .expect("append");
        headers
            .append("x-goog-upload-url", "https://upload.test/b")
            .expect("append");
        assert_eq!(
            headers.get("X-Goog-Upload-Url"),
            Some("https://upload.test/a")
        );
        assert_eq!(headers.get_all("x-goog-upload-url").len(), 2);
    }

    #[test]
    fn values_never_print() {
        let mut headers = Headers::new();
        headers
            .append("authorization", "Bearer secret")
            .expect("append");
        let printed = format!("{headers:?}");
        assert!(!printed.contains("secret"), "{printed}");
        assert!(printed.contains("authorization"), "{printed}");
    }

    #[test]
    fn a_multiline_value_is_refused() {
        let mut headers = Headers::new();
        assert!(headers.append("x-test", "a\r\nb").is_err());
        assert!(headers.append("bad name", "a").is_err());
    }
}
