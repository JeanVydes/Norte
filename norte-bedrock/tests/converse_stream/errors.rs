//! A stream that fails: truncated, or an exception after content.

use super::shared::*;

#[tokio::test]
async fn a_stream_without_message_stop_is_a_truncation() -> Result<()> {
    let (events, error) = decoded(&[frames::TEXT_HELLO]).await?;
    assert!(!events.is_empty(), "what arrived is kept");
    let error = error.ok_or_else(|| Error::Codec("a truncation was expected".to_owned()))?;
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Decode));
    assert!(error.to_string().contains("EOF"), "{error}");
    Ok(())
}

#[tokio::test]
async fn an_exception_frame_is_a_typed_error_after_the_content() -> Result<()> {
    let (events, error) = decoded(&[frames::TEXT_HELLO, frames::EXCEPTION_THROTTLE]).await?;
    let error = error.ok_or_else(|| Error::Codec("an error was expected".to_owned()))?;
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::RateLimited));
    assert!(error.to_string().contains("Rate exceeded"), "{error}");
    assert!(
        events.iter().any(|event| matches!(
            event,
            StreamEvent::TextDelta { text, .. } if text == "Hello "
        )),
        "what arrived before the failure is recoverable"
    );
    Ok(())
}
