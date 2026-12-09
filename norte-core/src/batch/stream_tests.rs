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
