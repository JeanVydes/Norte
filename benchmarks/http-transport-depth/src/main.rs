//! Exercises the public Responses adapter through the default native transport
//! against an independently-authored, persistent local HTTP/1.1 peer.

mod tls_h2;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    error::Error,
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use norte_core::{GenerationCapabilities, Message, Model, ModelRequest, StreamEvent};
use norte_http::{Endpoint, HttpTransport, ServiceBinding, VendorProfile, GenerationWire};
use norte_openai::OpenAiResponses;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
    time::timeout,
};

type BenchError = Box<dyn Error + Send + Sync>;

static TRACK_ALLOCATIONS: AtomicBool = AtomicBool::new(false);
static ALLOCATION_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOCATED_BYTES: AtomicUsize = AtomicUsize::new(0);
static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);

struct MeasuringAllocator;

#[global_allocator]
static ALLOCATOR: MeasuringAllocator = MeasuringAllocator;

unsafe impl GlobalAlloc for MeasuringAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            let live = LIVE_BYTES.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK_LIVE_BYTES.fetch_max(live, Ordering::Relaxed);
            if TRACK_ALLOCATIONS.load(Ordering::Relaxed) {
                ALLOCATION_COUNT.fetch_add(1, Ordering::Relaxed);
                ALLOCATED_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
            }
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) };
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(pointer, layout, new_size) };
        if !result.is_null() {
            if new_size >= layout.size() {
                let delta = new_size - layout.size();
                let live = LIVE_BYTES.fetch_add(delta, Ordering::Relaxed) + delta;
                PEAK_LIVE_BYTES.fetch_max(live, Ordering::Relaxed);
            } else {
                LIVE_BYTES.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
            if TRACK_ALLOCATIONS.load(Ordering::Relaxed) {
                ALLOCATION_COUNT.fetch_add(1, Ordering::Relaxed);
                ALLOCATED_BYTES.fetch_add(new_size, Ordering::Relaxed);
            }
        }
        result
    }
}

const HEADER_END: &[u8] = b"\r\n\r\n";
const EVENT_CREATED: &[u8] = b"data: {\"type\":\"response.created\",\"response\":{\"id\":\"loopback\",\"status\":\"in_progress\"}}\n\n";
const EVENT_DELTA: &[u8] =
    b"data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"fixture\"}\n\n";
const EVENT_DONE: &[u8] = b"data: {\"type\":\"response.completed\",\"response\":{\"id\":\"loopback\",\"status\":\"completed\"}}\n\n";

#[derive(Clone, Copy)]
enum Scenario {
    Reuse,
    Concurrent,
    LargeStream { events: usize, bytes: usize },
    Cancellation,
    RequestMemory,
}

#[derive(Default)]
struct Metrics {
    accepts: AtomicUsize,
    requests: AtomicUsize,
    active: AtomicUsize,
    maximum_active: AtomicUsize,
    client_closed: AtomicUsize,
}

struct Server {
    base_url: String,
    metrics: Arc<Metrics>,
    stop: oneshot::Sender<()>,
    task: JoinHandle<io::Result<()>>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), BenchError> {
    println!(
        "scenario cumulative_expected_requests observed_requests connections max_active elapsed_ms alloc_count alloc_bytes peak_live_delta retained_delta rss_kib hwm_kib"
    );
    reuse_scenario().await?;
    concurrent_scenario().await?;
    slow_consumer_scenario().await?;
    cancellation_scenario().await?;
    request_memory_scenario().await?;
    tls_h2::run().await?;
    Ok(())
}

async fn reuse_scenario() -> Result<(), BenchError> {
    let server = start_server(Scenario::Reuse).await?;
    let adapter = adapter(&server.base_url, None)?;
    let request = request(&adapter, "small repeated request");
    let before = Instant::now();
    let memory = measure_allocations(async {
        for _ in 0..40 {
            finish(&adapter, request.clone()).await?;
        }
        Ok::<(), BenchError>(())
    })
    .await?;
    let elapsed = before.elapsed();
    report("reuse", 40, elapsed, &memory, &server.metrics);
    stop_server(server).await?;
    Ok(())
}

async fn concurrent_scenario() -> Result<(), BenchError> {
    let server = start_server(Scenario::Concurrent).await?;
    let adapter = adapter(&server.base_url, None)?;
    let request = request(&adapter, "concurrent request");
    let before = Instant::now();
    let memory = measure_allocations(async {
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let adapter = adapter.clone();
            let request = request.clone();
            tasks.push(tokio::spawn(async move {
                for _ in 0..8 {
                    finish(&adapter, request.clone()).await?;
                }
                Ok::<(), BenchError>(())
            }));
        }
        for task in tasks {
            task.await??;
        }
        Ok::<(), BenchError>(())
    })
    .await?;
    report("concurrent", 64, before.elapsed(), &memory, &server.metrics);
    stop_server(server).await?;
    Ok(())
}

async fn slow_consumer_scenario() -> Result<(), BenchError> {
    let server = start_server(Scenario::LargeStream {
        events: 512,
        bytes: 8_192,
    })
    .await?;
    let adapter = adapter(&server.base_url, None)?;
    let request = request(&adapter, "slow consumer fixture");
    let before = Instant::now();
    let memory = measure_allocations(async {
        let mut stream = adapter.stream(request).await?;
        let mut deltas = 0_usize;
        while let Some(event) = stream.next().await {
            if matches!(event?, StreamEvent::TextDelta { .. }) {
                deltas += 1;
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        if deltas != 512 {
            return Err(format!("expected 512 deltas, received {deltas}").into());
        }
        Ok::<(), BenchError>(())
    })
    .await?;
    report(
        "slow_consumer_4MiB",
        1,
        before.elapsed(),
        &memory,
        &server.metrics,
    );
    stop_server(server).await?;
    Ok(())
}

async fn cancellation_scenario() -> Result<(), BenchError> {
    let server = start_server(Scenario::Cancellation).await?;
    let adapter = adapter(&server.base_url, None)?;
    let mut stream = adapter
        .stream(request(&adapter, "cancel after first event"))
        .await?;
    let first = timeout(Duration::from_secs(3), stream.next()).await?;
    if !matches!(first, Some(Ok(StreamEvent::ResponseMetadata { .. }))) {
        return Err("fixture did not expose response metadata before cancellation".into());
    }
    let baseline_live = LIVE_BYTES.load(Ordering::Relaxed);
    PEAK_LIVE_BYTES.store(baseline_live, Ordering::Relaxed);
    ALLOCATION_COUNT.store(0, Ordering::Relaxed);
    ALLOCATED_BYTES.store(0, Ordering::Relaxed);
    TRACK_ALLOCATIONS.store(true, Ordering::Relaxed);
    let cancelled_at = Instant::now();
    drop(stream);
    TRACK_ALLOCATIONS.store(false, Ordering::Relaxed);
    timeout(Duration::from_secs(2), async {
        while server.metrics.client_closed.load(Ordering::Relaxed) == 0 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await?;
    let elapsed = cancelled_at.elapsed();
    let memory = MemorySample {
        allocations: ALLOCATION_COUNT.load(Ordering::Relaxed),
        allocated_bytes: ALLOCATED_BYTES.load(Ordering::Relaxed),
        peak_delta: PEAK_LIVE_BYTES
            .load(Ordering::Relaxed)
            .saturating_sub(baseline_live),
        retained_delta: LIVE_BYTES
            .load(Ordering::Relaxed)
            .saturating_sub(baseline_live),
    };
    report(
        "cancel_after_metadata",
        1,
        elapsed,
        &memory,
        &server.metrics,
    );
    stop_server(server).await?;
    Ok(())
}

async fn request_memory_scenario() -> Result<(), BenchError> {
    for size in [4_096_usize, 65_536, 1_048_576, 4_194_304] {
        let server = start_server(Scenario::RequestMemory).await?;
        let adapter = adapter(&server.base_url, None)?;
        let payload = "x".repeat(size);
        let request = request(&adapter, &payload);
        finish(&adapter, request.clone()).await?;
        let steady_baseline = LIVE_BYTES.load(Ordering::Relaxed);
        for round in 0..8 {
            let before = Instant::now();
            let memory = measure_allocations(finish(&adapter, request.clone())).await?;
            report(
                &format!("request_{size}B_round_{round}"),
                round + 2,
                before.elapsed(),
                &memory,
                &server.metrics,
            );
            println!(
                "memory_growth {size} {round} {} {}",
                LIVE_BYTES
                    .load(Ordering::Relaxed)
                    .saturating_sub(steady_baseline),
                proc_memory("VmRSS:").unwrap_or_default(),
            );
        }
        stop_server(server).await?;
    }
    Ok(())
}

struct MemorySample {
    allocations: usize,
    allocated_bytes: usize,
    peak_delta: usize,
    retained_delta: usize,
}

async fn measure_allocations<F>(operation: F) -> Result<MemorySample, BenchError>
where
    F: std::future::Future<Output = Result<(), BenchError>>,
{
    let baseline = LIVE_BYTES.load(Ordering::Relaxed);
    PEAK_LIVE_BYTES.store(baseline, Ordering::Relaxed);
    ALLOCATION_COUNT.store(0, Ordering::Relaxed);
    ALLOCATED_BYTES.store(0, Ordering::Relaxed);
    TRACK_ALLOCATIONS.store(true, Ordering::Relaxed);
    operation.await?;
    TRACK_ALLOCATIONS.store(false, Ordering::Relaxed);
    Ok(MemorySample {
        allocations: ALLOCATION_COUNT.load(Ordering::Relaxed),
        allocated_bytes: ALLOCATED_BYTES.load(Ordering::Relaxed),
        peak_delta: PEAK_LIVE_BYTES
            .load(Ordering::Relaxed)
            .saturating_sub(baseline),
        retained_delta: LIVE_BYTES.load(Ordering::Relaxed).saturating_sub(baseline),
    })
}

fn report(
    name: &str,
    expected_requests: usize,
    elapsed: Duration,
    memory: &MemorySample,
    metrics: &Metrics,
) {
    println!(
        "{name} {expected_requests} {} {} {} {:.3} {} {} {} {} {} {}",
        metrics.requests.load(Ordering::Relaxed),
        metrics.accepts.load(Ordering::Relaxed),
        metrics.maximum_active.load(Ordering::Relaxed),
        elapsed.as_secs_f64() * 1_000.0,
        memory.allocations,
        memory.allocated_bytes,
        memory.peak_delta,
        memory.retained_delta,
        proc_memory("VmRSS:").unwrap_or_default(),
        proc_memory("VmHWM:").unwrap_or_default(),
    );
}

fn adapter(
    base_url: &str,
    transport: Option<Arc<dyn HttpTransport>>,
) -> Result<OpenAiResponses, BenchError> {
    let profile = VendorProfile::builder()
        .provider("loopback")
        .wire("openai.responses")
        .base_url(base_url)
        .endpoint(Endpoint::Responses, "responses")
        .build()?;
    let mut service = ServiceBinding::builder(profile);
    if let Some(transport) = transport {
        service = service.transport(transport);
    }
    let binding = service.build()?.bind_model("loopback")?;
    OpenAiResponses::new(binding, GenerationCapabilities::default()).map_err(Into::into)
}

fn request(adapter: &OpenAiResponses, text: &str) -> ModelRequest {
    ModelRequest::new(adapter.reference().clone(), vec![Message::user(text)])
}

async fn finish(adapter: &OpenAiResponses, request: ModelRequest) -> Result<(), BenchError> {
    let mut stream = adapter.stream(request).await?;
    let mut finished = false;
    while let Some(event) = stream.next().await {
        finished |= matches!(event?, StreamEvent::Finish(_));
    }
    if !finished {
        return Err("loopback stream omitted its terminal event".into());
    }
    Ok(())
}

async fn start_server(scenario: Scenario) -> Result<Server, BenchError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let metrics = Arc::new(Metrics::default());
    let server_metrics = Arc::clone(&metrics);
    let (stop, mut stopped) = oneshot::channel();
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stopped => break,
                accepted = listener.accept() => {
                    let (socket, _) = accepted?;
                    server_metrics.accepts.fetch_add(1, Ordering::Relaxed);
                    let metrics = Arc::clone(&server_metrics);
                    tokio::spawn(async move { let _ = serve(socket, scenario, metrics).await; });
                }
            }
        }
        Ok(())
    });
    Ok(Server {
        base_url: format!("http://{address}/v1"),
        metrics,
        stop,
        task,
    })
}

async fn stop_server(server: Server) -> Result<(), BenchError> {
    let _ = server.stop.send(());
    timeout(Duration::from_secs(2), server.task).await???;
    Ok(())
}

async fn serve(mut socket: TcpStream, scenario: Scenario, metrics: Arc<Metrics>) -> io::Result<()> {
    let mut buffered = Vec::with_capacity(2_048);
    loop {
        let Some(request_bytes) = read_request(&mut socket, &mut buffered).await? else {
            return Ok(());
        };
        let _ = request_bytes;
        metrics.requests.fetch_add(1, Ordering::Relaxed);
        let active = metrics.active.fetch_add(1, Ordering::Relaxed) + 1;
        metrics.maximum_active.fetch_max(active, Ordering::Relaxed);
        let response = respond(&mut socket, scenario, &metrics).await;
        metrics.active.fetch_sub(1, Ordering::Relaxed);
        response?;
        if matches!(scenario, Scenario::Cancellation) {
            return Ok(());
        }
    }
}

async fn read_request(socket: &mut TcpStream, buffered: &mut Vec<u8>) -> io::Result<Option<usize>> {
    let mut chunk = [0_u8; 8_192];
    let header_end = loop {
        if let Some(position) = buffered
            .windows(HEADER_END.len())
            .position(|window| window == HEADER_END)
        {
            break position + HEADER_END.len();
        }
        let length = socket.read(&mut chunk).await?;
        if length == 0 {
            return Ok(None);
        }
        buffered.extend_from_slice(&chunk[..length]);
    };
    let header = std::str::from_utf8(&buffered[..header_end])
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let body_length = header
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length: ")
                .and_then(|length| length.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let total = header_end.saturating_add(body_length);
    while buffered.len() < total {
        let length = socket.read(&mut chunk).await?;
        if length == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "partial HTTP request body",
            ));
        }
        buffered.extend_from_slice(&chunk[..length]);
    }
    buffered.drain(..total);
    Ok(Some(total))
}

async fn respond(socket: &mut TcpStream, scenario: Scenario, metrics: &Metrics) -> io::Result<()> {
    if matches!(scenario, Scenario::Concurrent) {
        tokio::time::sleep(Duration::from_millis(8)).await;
    }
    if matches!(scenario, Scenario::Cancellation) {
        write_response_head(socket, None).await?;
        write_chunk(socket, EVENT_CREATED).await?;
        socket.flush().await?;
        let mut close_probe = [0_u8; 1];
        tokio::select! {
            read = socket.read(&mut close_probe) => {
                if read.unwrap_or_default() == 0 {
                    metrics.client_closed.fetch_add(1, Ordering::Relaxed);
                }
            }
            () = tokio::time::sleep(Duration::from_secs(10)) => {}
        }
        return Ok(());
    }
    if let Scenario::LargeStream { events, bytes } = scenario {
        write_response_head(socket, None).await?;
        write_chunk(socket, EVENT_CREATED).await?;
        let delta = delta_frame(bytes);
        for _ in 0..events {
            write_chunk(socket, &delta).await?;
        }
        write_chunk(socket, EVENT_DONE).await?;
        socket.write_all(b"0\r\n\r\n").await?;
        socket.flush().await?;
        return Ok(());
    }
    let response = [EVENT_CREATED, EVENT_DELTA, EVENT_DONE].concat();
    write_response_head(socket, Some(response.len())).await?;
    socket.write_all(&response).await?;
    socket.flush().await
}

async fn write_response_head(
    socket: &mut TcpStream,
    content_length: Option<usize>,
) -> io::Result<()> {
    let framing = content_length.map_or_else(
        || "transfer-encoding: chunked\r\n".to_owned(),
        |length| format!("content-length: {length}\r\n"),
    );
    socket
        .write_all(
            format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n{framing}connection: keep-alive\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
}

async fn write_chunk(socket: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
    socket
        .write_all(format!("{:X}\r\n", bytes.len()).as_bytes())
        .await?;
    socket.write_all(bytes).await?;
    socket.write_all(b"\r\n").await
}

fn delta_frame(bytes: usize) -> Vec<u8> {
    let data = "x".repeat(bytes);
    let value = serde_json::json!({
        "type": "response.output_text.delta",
        "output_index": 0,
        "delta": data
    });
    format!("data: {value}\n\n").into_bytes()
}

fn proc_memory(field: &str) -> Option<usize> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix(field)?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
}
