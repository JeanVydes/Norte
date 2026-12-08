use super::shared::*;

#[test]
fn continuity_survives_before_and_after_part_completion() {
    use crate::domain::continuity::{ContinuityScope, ContinuityToken};

    let token = ContinuityToken::new(
        "test.wire".parse().expect("wire family"),
        ContinuityScope::Any,
        1,
        vec![1, 2],
    );
    for attach_before in [true, false] {
        let mut accumulator = accumulator();
        if attach_before {
            accumulator
                .attach_continuity(0, token.clone())
                .expect("within budget");
        }
        let completed = accumulator
            .apply(StreamEvent::Part {
                index: 0,
                part: Part::text("complete"),
            })
            .expect("part")
            .expect("completed part");
        if attach_before {
            assert_eq!(completed.continuity(), Some(&token));
        } else {
            accumulator
                .attach_continuity(0, token.clone())
                .expect("within budget");
        }
        assert_eq!(
            accumulator.finish().expect("finish").parts[0].continuity(),
            Some(&token)
        );
    }

    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::ToolCallStart {
            index: 0,
            call_id: CallId::new(),
            name: "list".to_owned(),
        })
        .expect("start");
    accumulator
        .apply(StreamEvent::ToolCallDone { index: 0 })
        .expect("done");
    accumulator
        .attach_continuity(0, token.clone())
        .expect("within budget");
    assert_eq!(
        accumulator.finish().expect("finish").parts[0].continuity(),
        Some(&token)
    );
}

#[test]
fn restarting_an_index_does_not_discard_partial_content() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "partial".to_owned(),
        })
        .expect("delta");
    assert!(matches!(
        accumulator.apply(StreamEvent::TextStart { index: 0 }),
        Err(Error::Codec(_))
    ));
    assert_eq!(
        accumulator.finish().expect("recover partial").parts,
        vec![Part::text("partial")]
    );
}

#[test]
fn closed_indices_cannot_be_reopened_by_deltas() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "partial".to_owned(),
        })
        .expect("delta");
    accumulator
        .apply(StreamEvent::Part {
            index: 0,
            part: Part::text("complete"),
        })
        .expect("part");
    for event in [
        StreamEvent::TextStart { index: 0 },
        StreamEvent::TextDelta {
            index: 0,
            text: "replacement".to_owned(),
        },
    ] {
        assert!(matches!(accumulator.apply(event), Err(Error::Codec(_))));
    }
    assert_eq!(
        accumulator.finish().expect("finish").parts,
        vec![Part::text("complete")]
    );
}

#[test]
fn tool_argument_parsing_agrees_at_done_and_finish() {
    for arguments in ["", " \n\t", "{\"path\":\"/tmp/a\"}", "{"] {
        let mut accumulator = accumulator();
        accumulator
            .apply(StreamEvent::ToolCallDelta {
                index: 0,
                call_id: CallId::new(),
                name: Some("read_file".to_owned()),
                arguments: arguments.to_owned(),
            })
            .expect("delta");
        let finished = accumulator.clone().finish();
        let closed = accumulator.apply(StreamEvent::ToolCallDone { index: 0 });
        match (finished, closed) {
            (Ok(finished), Ok(Some(closed))) => {
                assert_eq!(finished.parts, vec![closed]);
                assert_eq!(accumulator.finish().expect("finish").parts, finished.parts);
            }
            (Err(Error::Codec(finished)), Err(Error::Codec(closed))) => {
                assert_eq!(finished, closed);
            }
            other => panic!("parsing disagreed: {other:?}"),
        }
    }
}

#[test]
fn logprobs_do_not_reach_the_accumulator() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::TextStart { index: 0 })
        .expect("start");
    accumulator
        .apply(StreamEvent::Logprobs {
            index: 0,
            entries: vec![TokenLogprob {
                token: "rust".to_owned(),
                logprob: LogprobValue::new(-0.25),
                bytes: None,
                alternatives: Vec::new(),
                extension: BTreeMap::new(),
            }],
        })
        .expect("logprobs");
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "rust".to_owned(),
        })
        .expect("delta");
    let result = accumulator.finish().expect("finish");
    assert_eq!(
        result.parts,
        vec![Part::text("rust")],
        "probabilities are informational and leave no part behind"
    );
}
