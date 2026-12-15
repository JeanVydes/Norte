use super::shared::*;
use crate::{ContinuityScope, ContinuityToken};

fn token(bytes: &[u8]) -> ContinuityToken {
    ContinuityToken::new(
        "test.wire".parse().expect("wire family"),
        ContinuityScope::Any,
        1,
        bytes.to_vec(),
    )
}

#[test]
fn continuity_survives_before_and_after_part_completion() {
    let token = token(&[1, 2]);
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

#[test]
fn replacement_charges_only_current_token_before_and_after_close() -> Result<()> {
    for close_before_replacement in [false, true] {
        let mut fold = StreamAccumulator::new(StreamLimits {
            max_total_bytes: 6,
            max_continuity_bytes: 5,
            ..StreamLimits::default()
        });
        fold.apply(StreamEvent::TextStart { index: 0 })?;
        fold.attach_continuity(1, token(&[8, 9]))?;
        fold.attach_continuity(0, token(&[1, 2, 3]))?;
        let close = |fold: &mut StreamAccumulator| {
            fold.apply(StreamEvent::Part {
                index: 0,
                part: Part::text("complete"),
            })
        };
        if close_before_replacement {
            close(&mut fold)?;
        }

        let grown = token(&[4, 0, 255, 128]);
        fold.attach_continuity(0, grown.clone())?;
        for (bytes, limit, label) in [(5, 6, "streamed answer"), (6, 5, "continuity token")] {
            let refused = fold.attach_continuity(0, token(&vec![0; bytes]));
            assert!(
                matches!(refused, Err(Error::LimitExceeded { what, limit: n })
                if what == label && n == limit)
            );
        }

        let (recovered, failures) = fold.clone().recover();
        assert!(failures.is_empty());
        assert_eq!(recovered.parts[0].continuity(), Some(&grown));

        fold.attach_continuity(0, token(&[6, 7]))?;
        fold.attach_continuity(0, token(&[128, 0]))?;
        fold.attach_continuity(2, token(&[10, 11]))?;
        if !close_before_replacement {
            close(&mut fold)?;
        }
        assert!(matches!(close(&mut fold), Err(Error::Codec(_))));
        assert!(
            fold.apply(StreamEvent::ToolCallDone { index: 0 })?
                .is_none()
        );
        assert!(matches!(
            fold.attach_continuity(0, token(&[12, 13, 14])),
            Err(Error::LimitExceeded { limit: 6, .. })
        ));
        let equal = token(&[13, 14]);
        fold.attach_continuity(0, equal.clone())?;
        assert_eq!(fold.finish()?.parts[0].continuity(), Some(&equal));
    }
    Ok(())
}

#[test]
fn embedded_token_is_not_budget_credit_from_another_index() -> Result<()> {
    let mut fold = StreamAccumulator::new(StreamLimits {
        max_total_bytes: 4,
        ..StreamLimits::default()
    });
    let mut embedded = TextPart::new("embedded");
    embedded.continuity = Some(token(&[0, 128, 255]));
    let part = Part::Text(embedded);
    fold.apply(StreamEvent::Part {
        index: 0,
        part: part.clone(),
    })?;
    let charged = token(&[1, 2, 3, 4]);
    fold.attach_continuity(1, charged.clone())?;
    let refused = fold.attach_continuity(0, token(&[9]));
    assert!(matches!(
        refused,
        Err(Error::LimitExceeded { limit: 4, .. })
    ));
    fold.apply(StreamEvent::Part {
        index: 1,
        part: Part::text("charged"),
    })?;
    let (recovered, failures) = fold.clone().recover();
    assert!(failures.is_empty());
    assert_eq!(recovered.parts[0], part);
    assert_eq!(recovered.parts[1].continuity(), Some(&charged));

    fold.attach_continuity(1, token(&[5, 6]))?;
    fold.attach_continuity(0, token(&[7, 8]))?;
    let equal = token(&[255, 0]);
    fold.attach_continuity(0, equal.clone())?;
    assert_eq!(fold.finish()?.parts[0].continuity(), Some(&equal));
    Ok(())
}

#[test]
fn unsupported_part_replaces_its_fallback_without_exposing_it() -> Result<()> {
    let mut fold = StreamAccumulator::new(StreamLimits {
        max_total_bytes: 4,
        ..StreamLimits::default()
    });
    let refusal = Part::Refusal(RefusalPart {
        text: "refused".into(),
    });
    fold.attach_continuity(0, token(&[0, 1]))?;
    fold.apply(StreamEvent::Part {
        index: 0,
        part: refusal.clone(),
    })?;
    assert!(matches!(
        fold.attach_continuity(0, token(&[2, 3, 4])),
        Err(Error::LimitExceeded { limit: 4, .. })
    ));
    fold.attach_continuity(0, token(&[5, 6]))?;
    fold.attach_continuity(0, token(&[7, 8]))?;
    assert_eq!(fold.finish()?.parts, vec![refusal]);
    Ok(())
}
