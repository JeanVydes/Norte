//! Compare the prior Value pipeline with production typed encoding through the same port.

use std::{
    hint::black_box,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use bytes::Bytes;
use futures_util::TryStreamExt;
use norte_core::{GenerationCapabilities, Message, Model, ModelRequest, Result, StreamEvent};
use norte_http::{
    AuthScheme, Body, Endpoint, HttpHead, HttpRequest, HttpResponse, HttpTransport,
    ServiceBinding, VendorProfile,
};
use norte_openai::{OpenAiResponses, WIRE_RESPONSES, presets};

#[derive(Default)]
struct ScriptedTransport(AtomicUsize);

impl HttpTransport for ScriptedTransport {
    fn send(&self, request: HttpRequest) -> norte_http::port::TransportFuture<'_> {
        Box::pin(async move {
            let Body::Bytes { bytes, .. } = request.body else {
                return Err(norte_core::Error::Codec("expected a JSON request".into()));
            };
            self.0.store(black_box(bytes.len()), Ordering::Relaxed);
            let start = Bytes::from_static(b"data: {\"type\":\"response.output_text.delta\",");
            let end = Bytes::from_static(
                b"\"output_index\":0,\"delta\":\"ok\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n",
            );
            Ok(HttpResponse {
                head: HttpHead {
                    status: 200,
                    ..HttpHead::default()
                },
                body: Box::pin(futures_util::stream::iter([Ok(start), Ok(end)])),
            })
        })
    }
}

async fn consume(adapter: &OpenAiResponses, request: ModelRequest, use_value: bool) -> Result<()> {
    let mut stream = if use_value {
        let body = adapter.request_body(&request)?;
        let profile = adapter.profile();
        let path = profile.endpoint_for(adapter.reference(), Endpoint::Responses)?;
        let sse =
            norte_http::ported::open_stream(adapter.transport().as_ref(), profile, &path, &body)
                .await?;
        adapter.decode_stream(sse)
    } else {
        adapter.stream(request).await?
    };
    let mut received_finish = false;
    while let Some(event) = stream.try_next().await? {
        received_finish |= matches!(black_box(event), StreamEvent::Finish(_));
    }
    if !received_finish {
        return Err(norte_core::Error::Codec(
            "fixture omitted its terminal event".into(),
        ));
    }
    Ok(())
}

fn latency(mut samples: Vec<f64>) -> [f64; 3] {
    samples.sort_by(f64::total_cmp);
    [50, 95, 99].map(|p| samples[samples.len() * p / 100])
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let transport = Arc::new(ScriptedTransport::default());
    let profile = VendorProfile::builder()
        .preset(presets::responses()?)
        .auth(AuthScheme::bearer("placeholder"))
        .build()?;
    let adapter = OpenAiResponses::new(
        ServiceBinding::builder(profile)
            .transport(transport.clone())
            .build()?
            .bind_model("fixture")?,
        GenerationCapabilities::default(),
    )?;
    println!(
        "messages input_bytes request_bytes baseline_p50_ms baseline_p95_ms baseline_p99_ms typed_p50_ms typed_p95_ms typed_p99_ms"
    );
    for (messages, repeats) in [(16, 200), (1024, 120), (8192, 60)] {
        let text = "mixed UTF-8 input: café, 日本語, and a quoted string \"abc\". ".repeat(12);
        let request = ModelRequest::new(
            adapter.reference().clone(),
            (0..messages).map(|_| Message::user(text.clone())).collect(),
        );
        consume(&adapter, request.clone(), true).await?;
        let bytes = transport.0.load(Ordering::Relaxed);
        consume(&adapter, request.clone(), false).await?;
        assert_eq!(bytes, transport.0.load(Ordering::Relaxed));

        let mut baseline = Vec::with_capacity(repeats);
        let mut typed = Vec::with_capacity(repeats);
        for round in 0..repeats {
            for use_value in [round % 2 == 0, round % 2 != 0] {
                let request = request.clone();
                let now = Instant::now();
                consume(&adapter, request, use_value).await?;
                let ms = now.elapsed().as_secs_f64() * 1000.0;
                if use_value {
                    baseline.push(ms);
                } else {
                    typed.push(ms);
                }
            }
        }
        let [b50, b95, b99] = latency(baseline);
        let [t50, t95, t99] = latency(typed);
        println!(
            "{messages} {} {bytes} {b50:.3} {b95:.3} {b99:.3} {t50:.3} {t95:.3} {t99:.3}",
            text.len() * messages
        );
    }
    Ok(())
}
