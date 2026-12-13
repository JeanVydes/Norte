//! Measures the real Responses adapter and native HTTP transport against a
//! local server that independently emits a small SSE response.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use futures_util::TryStreamExt;
use norte_core::{GenerationCapabilities, Message, Model, ModelRequest, StreamEvent};
use norte_http::{Endpoint, ServiceBinding, VendorProfile, GenerationWire};
use norte_openai::OpenAiResponses;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

thread_local! {
    /// Count only allocations made by the benchmark thread, excluding the
    /// concurrent loopback server's request parsing and response writes.
    static TRACK_ALLOCATIONS: Cell<bool> = const { Cell::new(false) };
}

static ALLOCATION_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOCATED_BYTES: AtomicUsize = AtomicUsize::new(0);

struct CountingAllocator;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACK_ALLOCATIONS.try_with(Cell::get).unwrap_or(false) {
            ALLOCATION_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOCATED_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        // SAFETY: The system allocator receives the unchanged layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: The pointer and layout were returned by this same system allocator.
        unsafe { System.dealloc(pointer, layout) };
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if TRACK_ALLOCATIONS.try_with(Cell::get).unwrap_or(false) {
            ALLOCATION_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOCATED_BYTES.fetch_add(new_size, Ordering::Relaxed);
        }
        // SAFETY: The pointer, old layout and new size follow GlobalAlloc's contract.
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

const RESPONSE: &[u8] = b"data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"loopback\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"local\",\"status\":\"completed\"}}\n\n";
const HEADER_END: &[u8] = b"\r\n\r\n";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let accepted = Arc::new(AtomicUsize::new(0));
    let server_count = Arc::clone(&accepted);
    let (stop, stopped) = oneshot::channel();
    let server = tokio::spawn(async move {
        tokio::select! {
            () = async {
                loop {
                    let Ok((socket, _)) = listener.accept().await else { break };
                    server_count.fetch_add(1, Ordering::Relaxed);
                    tokio::spawn(async move { let _ = serve(socket).await; });
                }
            } => (),
            _ = stopped => (),
        }
    });

    let profile = VendorProfile::builder()
        .provider("fixture")
        .wire("openai.responses")
        .base_url(format!("http://{address}/v1"))
        .endpoint(Endpoint::Responses, "responses")
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model("loopback")?;
    let adapter = OpenAiResponses::new(binding, GenerationCapabilities::default())?;

    println!(
        "messages request_bytes response_bytes encoder_allocations encoder_requested_bytes repeats median_us p95_us connections vmrss_kib vmhwm_kib"
    );
    for messages in [1_usize, 16, 128, 1_024] {
        let request = ModelRequest::new(
            adapter.reference().clone(),
            (0..messages)
                .map(|_| Message::user("deterministic UTF-8 context: café; 東京"))
                .collect(),
        );
        let body_bytes = serde_json::to_vec(&adapter.request_body(&request)?)?.len();
        let (allocation_count, allocated_bytes) = encode_allocation_sample(&adapter, &request)?;
        consume(&adapter, request.clone()).await?;
        let repeats = 31;
        let mut samples = Vec::with_capacity(repeats);
        for _ in 0..repeats {
            let start = Instant::now();
            consume(&adapter, request.clone()).await?;
            samples.push(start.elapsed().as_micros());
        }
        let mut ordered_samples = samples.clone();
        ordered_samples.sort_unstable();
        let median = ordered_samples[repeats / 2];
        let p95 = ordered_samples[(repeats * 95 / 100).min(repeats - 1)];
        let rss_kib = proc_memory("VmRSS:").map_or_else(|| "n/a".into(), |value| value.to_string());
        let hwm_kib = proc_memory("VmHWM:").map_or_else(|| "n/a".into(), |value| value.to_string());
        println!(
            "{messages} {body_bytes} {} {allocation_count} {allocated_bytes} {repeats} {median} {p95} {} {rss_kib} {hwm_kib}",
            RESPONSE.len(),
            accepted.load(Ordering::Relaxed),
        );
        for (round, elapsed_us) in samples.iter().enumerate() {
            println!("sample,{messages},{round},{elapsed_us}");
        }
    }
    let _ = stop.send(());
    server.await?;
    Ok(())
}

fn encode_allocation_sample(
    adapter: &OpenAiResponses,
    request: &ModelRequest,
) -> Result<(usize, usize), Box<dyn Error>> {
    // Warm thread-local state before enabling the allocator counters.
    TRACK_ALLOCATIONS.with(|tracking| tracking.set(false));
    let _ = serde_json::to_vec(&adapter.request_body(request)?)?;
    ALLOCATION_COUNT.store(0, Ordering::Relaxed);
    ALLOCATED_BYTES.store(0, Ordering::Relaxed);
    TRACK_ALLOCATIONS.with(|tracking| tracking.set(true));
    let encoded = serde_json::to_vec(&adapter.request_body(request)?)?;
    TRACK_ALLOCATIONS.with(|tracking| tracking.set(false));
    std::hint::black_box(encoded);
    Ok((
        ALLOCATION_COUNT.load(Ordering::Relaxed),
        ALLOCATED_BYTES.load(Ordering::Relaxed),
    ))
}

fn proc_memory(field: &str) -> Option<usize> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            let value = line.strip_prefix(field)?.split_whitespace().next()?;
            value.parse().ok()
        })
}

async fn consume(adapter: &OpenAiResponses, request: ModelRequest) -> Result<(), Box<dyn Error>> {
    let mut stream = adapter.stream(request).await?;
    let mut finished = false;
    while let Some(event) = stream.try_next().await? {
        finished |= matches!(event, StreamEvent::Finish(_));
    }
    if !finished {
        return Err("loopback fixture did not produce a terminal event".into());
    }
    Ok(())
}

async fn serve(mut socket: TcpStream) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut request = Vec::with_capacity(2_048);
    let mut chunk = [0_u8; 1_024];
    let header_end = loop {
        let length = socket.read(&mut chunk).await?;
        if length == 0 {
            return Err("connection closed before request headers".into());
        }
        request.extend_from_slice(&chunk[..length]);
        if let Some(position) = request
            .windows(HEADER_END.len())
            .position(|window| window == HEADER_END)
        {
            break position + HEADER_END.len();
        }
    };
    let header = std::str::from_utf8(&request[..header_end])?;
    let content_length = header
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length: ")
                .and_then(|value| value.parse::<usize>().ok())
        })
        .unwrap_or(0);
    let mut remaining = content_length.saturating_sub(request.len().saturating_sub(header_end));
    while remaining > 0 {
        let length = socket.read(&mut chunk).await?;
        if length == 0 {
            return Err("connection closed during request body".into());
        }
        remaining = remaining.saturating_sub(length);
    }
    let response_head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        RESPONSE.len()
    );
    socket.write_all(response_head.as_bytes()).await?;
    socket.write_all(RESPONSE).await?;
    socket.shutdown().await?;
    Ok(())
}
