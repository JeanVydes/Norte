use super::*;
use bytes::Bytes;
use futures_util::{StreamExt, stream};

fn decode(line: &[u8]) -> Result<ItemResult<()>> {
    let key = std::str::from_utf8(line).map_err(|e| Error::Codec(e.to_string()))?;
    Ok(ItemResult {
        id: ItemId::new(key)?,
        outcome: ItemOutcome::Succeeded(()),
    })
}
#[tokio::test]
async fn yields_across_chunks_before_polling_later_error() {
    let input = stream::iter([
        Ok(Bytes::from_static(b"fo")),
        Ok(Bytes::from_static(b"o\nbar\n")),
        Err(Error::Cancelled),
    ]);
    let mut rows = stream_jsonl(Box::pin(input), ResultLimits::default(), decode);
    assert_eq!(
        rows.next().await.expect("first").expect("row").id.as_str(),
        "foo"
    );
    assert_eq!(
        rows.next().await.expect("second").expect("row").id.as_str(),
        "bar"
    );
    assert!(matches!(rows.next().await, Some(Err(Error::Cancelled))));
    assert!(rows.next().await.is_none());
}
#[tokio::test]
async fn enforces_row_size_count_and_duplicate_checks_at_eof() {
    for (body, bounds) in [
        (b"aa".as_slice(), (1, 5)),
        (b"a\nb", (5, 1)),
        (b"a\na", (5, 5)),
    ] {
        let mut rows = stream_jsonl(
            Box::pin(stream::iter([Ok(Bytes::from_static(body))])),
            ResultLimits {
                line_bytes: bounds.0,
                records: bounds.1,
            },
            decode,
        );
        if body.contains(&b'\n') {
            assert!(rows.next().await.expect("first").is_ok());
        }
        assert!(rows.next().await.expect("result").is_err());
    }
}

#[tokio::test]
async fn final_unterminated_row_does_not_repoll_the_transport_after_eof() {
    // Unlike an iterator, this transport refuses any polls after its first None.
    for (bytes, expected) in [
        (b"final".as_slice(), Some("final")),
        (b"  ".as_slice(), None),
    ] {
        let body = stream::unfold(Some(Bytes::from_static(bytes)), |chunk| async move {
            chunk.map(|chunk| (Ok(chunk), None))
        });
        let mut rows = stream_jsonl(Box::pin(body), ResultLimits::default(), decode);
        if let Some(id) = expected {
            assert_eq!(
                rows.next().await.expect("item").expect("row").id.as_str(),
                id
            );
        }
        assert!(rows.next().await.is_none());
    }
}
#[test]
fn cumulative_batch_wire_size_includes_escaping_and_delimiters() -> Result<()> {
    let mut body = BatchBody::new(8);
    body.literal(b"[")?;
    body.json(&"\n")?;
    body.literal(b",")?;
    assert!(matches!(body.json(&"a"), Err(Error::LimitExceeded { .. })));
    body.literal(b"0]")?;
    assert_eq!(body.finish(), br#"["\n",0]"#);
    Ok(())
}

#[test]
fn buffered_results_enforce_limits_before_decoding_and_keep_the_final_line() -> Result<()> {
    let limits = ResultLimits {
        line_bytes: 2,
        records: 1,
    };
    let kept = decode_jsonl_with_limits(b" \na", limits, decode)?;
    assert_eq!(kept.first().expect("last row").id.as_str(), "a");
    for (data, expected_decodes) in [(b"abc".as_slice(), 0), (b"   ", 0), (b"a\nb", 1)] {
        let mut calls = 0;
        let res = decode_jsonl_with_limits(data, limits, |row| {
            calls += 1;
            decode(row)
        });
        assert!(matches!(res, Err(Error::LimitExceeded { .. })));
        assert_eq!(calls, expected_decodes);
    }
    assert!(matches!(
        decode_jsonl(b"x\nx", decode),
        Err(Error::Codec(_))
    ));
    Ok(())
}
