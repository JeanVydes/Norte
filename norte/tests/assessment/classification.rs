use norte_core::{
    Error, Result,
    classification::{ClassificationInput, Classifier},
};
use norte_http::Endpoint;
use norte_mistral::classification::MistralClassifier;
use norte_testing::files_server::{Answer, Server};
use serde_json::{Value, json};

use super::support;

#[tokio::test]
async fn classifier_preserves_independent_targets_and_uncalibrated_scores() -> Result<()> {
    let s = Server::start(vec![
        Answer::json(
            r#"{"id":"x","model":"m","results":[{"color":{"scores":{"blue":4,"green":-1}}},{"shape":{"scores":{"circle":0.05}}}],"usage":{"prompt_tokens":21,"request_count":1}}"#,
        ),
        Answer::json(r#"{"id":"x","model":"m","results":[]}"#),
        Answer::status("429 Too Many Requests"),
    ]);
    let a = MistralClassifier::new(support::bind_wire(
        &s,
        Endpoint::Classification,
        "classifications",
        1024,
        norte_mistral::WIRE_CLASSIFICATION,
    )?)?;
    let text = vec!["blue".into(), "round".into()];
    let res = a.classify(ClassificationInput::Texts(&text)).await?;
    assert_eq!(
        res.results[0]["color"]["green"].to_bits(),
        (-1_f64).to_bits()
    );
    assert_eq!(res.usage.expect("usage").vendor["request_count"], 1);
    assert!(matches!(
        a.classify(ClassificationInput::Texts(&text)).await,
        Err(Error::Codec(_))
    ));
    assert!(matches!(
        a.classify(ClassificationInput::Texts(&text)).await,
        Err(Error::Provider(_))
    ));
    let sent = s.recorded();
    assert_eq!(sent[0].path(), "/classifications");
    assert_eq!(
        serde_json::from_slice::<Value>(&sent[0].body)?["input"],
        json!(text)
    );
    Ok(())
}
