//! Sustained synthetic loopback traffic through Norte's public Responses adapter.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    error::Error,
    fs,
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use norte_core::{GenerationCapabilities, Message, Model, ModelRequest, StreamEvent};
use norte_http::{Endpoint, ServiceBinding, VendorProfile, GenerationWire};
use norte_openai::OpenAiResponses;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

type BenchError = Box<dyn Error + Send + Sync>;
const RUN_FOR: Duration = Duration::from_secs(15 * 60);
const SAMPLE_EVERY: Duration = Duration::from_secs(10);
const WORKERS: usize = 8;
const HEADER_END: &[u8] = b"\r\n\r\n";
const CREATED: &[u8] = b"data: {\"type\":\"response.created\",\"response\":{\"id\":\"fixture\",\"status\":\"in_progress\"}}\n\n";
const DELTA: &[u8] = b"data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"synthetic\"}\n\n";
const DONE: &[u8] = b"data: {\"type\":\"response.completed\",\"response\":{\"id\":\"fixture\",\"status\":\"completed\"}}\n\n";

static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

struct CountingAllocator;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

// SAFETY: Each operation delegates allocation ownership to `System`; counters only observe sizes.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            let live = LIVE_BYTES.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK_BYTES.fetch_max(live, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) };
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(pointer, layout, size) };
        if !result.is_null() {
            if size >= layout.size() {
                let delta = size - layout.size();
                let live = LIVE_BYTES.fetch_add(delta, Ordering::Relaxed) + delta;
                PEAK_BYTES.fetch_max(live, Ordering::Relaxed);
            } else {
                LIVE_BYTES.fetch_sub(layout.size() - size, Ordering::Relaxed);
            }
        }
        result
    }
}

#[derive(Default)]
struct Metrics {
    accepted: AtomicUsize,
    requests: AtomicUsize,
    active_sockets: AtomicUsize,
    peak_sockets: AtomicUsize,
}

struct Peer {
    url: String,
    metrics: Arc<Metrics>,
    stop: oneshot::Sender<()>,
    task: JoinHandle<io::Result<()>>,
}

#[tokio::main]
async fn main() -> Result<(), BenchError> {
    let peer = start_peer().await?;
    let adapter = make_adapter(&peer.url)?;
    let stop = Arc::new(AtomicBool::new(false));
    let successes = Arc::new(AtomicU64::new(0));
    let failures = Arc::new(AtomicU64::new(0));
    let window_errors = Arc::new(AtomicU64::new(0));
    let latencies = Arc::new(tokio::sync::Mutex::new(Vec::with_capacity(20_000)));
    let mut clients = JoinSet::new();
    for worker in 0..WORKERS {
        clients.spawn(run_worker(
            worker,
            adapter.clone(),
            Arc::clone(&stop),
            Arc::clone(&successes),
            Arc::clone(&failures),
            Arc::clone(&window_errors),
            Arc::clone(&latencies),
        ));
    }

    println!(
        "{{\"kind\":\"metadata\",\"duration_seconds\":900,\"sample_seconds\":10,\"workers\":8,\"peer\":\"synthetic_loopback_http11\"}}"
    );
    io::stdout().flush()?;
    let started = Instant::now();
    let mut next_sample = SAMPLE_EVERY;
    while next_sample < RUN_FOR {
        tokio::time::sleep_until(tokio::time::Instant::now() + (next_sample - started.elapsed()))
            .await;
        sample(
            started,
            SAMPLE_EVERY,
            &peer.metrics,
            &successes,
            &window_errors,
            &latencies,
            clients.len(),
        )
        .await?;
        next_sample += SAMPLE_EVERY;
    }
    tokio::time::sleep(RUN_FOR.saturating_sub(started.elapsed())).await;
    stop.store(true, Ordering::Relaxed);
    while let Some(result) = clients.join_next().await {
        result??;
    }
    sample(
        started,
        SAMPLE_EVERY,
        &peer.metrics,
        &successes,
        &window_errors,
        &latencies,
        clients.len(),
    )
    .await?;
    stop_peer(peer).await?;
    println!(
        "{{\"kind\":\"summary\",\"successes\":{},\"failures\":{},\"elapsed_seconds\":{:.3}}}",
        successes.load(Ordering::Relaxed),
        failures.load(Ordering::Relaxed),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

async fn run_worker(
    worker: usize,
    adapter: OpenAiResponses,
    stop: Arc<AtomicBool>,
    successes: Arc<AtomicU64>,
    failures: Arc<AtomicU64>,
    window_errors: Arc<AtomicU64>,
    latencies: Arc<tokio::sync::Mutex<Vec<(usize, u64)>>>,
) -> Result<(), BenchError> {
    let mut sequence = worker;
    while !stop.load(Ordering::Relaxed) {
        let size = match sequence % 3 {
            0 => 128,
            1 => 4_096,
            _ => 65_536,
        };
        let text = format!(
            "synthetic soak worker {worker} iteration {sequence}: {}",
            "x".repeat(size)
        );
        let request = request(&adapter, &text);
        let started = Instant::now();
        match timeout(Duration::from_secs(10), finish(&adapter, request)).await {
            Ok(Ok(())) => {
                successes.fetch_add(1, Ordering::Relaxed);
                latencies.lock().await.push((
                    size,
                    started.elapsed().as_micros().min(u64::MAX as u128) as u64,
                ));
            }
            Ok(Err(_)) | Err(_) => {
                failures.fetch_add(1, Ordering::Relaxed);
                window_errors.fetch_add(1, Ordering::Relaxed);
            }
        }
        sequence += 1;
    }
    Ok(())
}

async fn sample(
    started: Instant,
    window: Duration,
    peer: &Metrics,
    successes: &AtomicU64,
    window_errors: &AtomicU64,
    latencies: &tokio::sync::Mutex<Vec<(usize, u64)>>,
    live_client_tasks: usize,
) -> io::Result<()> {
    let values = std::mem::take(&mut *latencies.lock().await);
    let mut times = values.iter().map(|(_, micros)| *micros).collect::<Vec<_>>();
    times.sort_unstable();
    let p50 = percentile(&times, 50);
    let p95 = percentile(&times, 95);
    let (small, medium, large) = values.iter().fold((0, 0, 0), |mut counts, (size, _)| {
        match size {
            128 => counts.0 += 1,
            4_096 => counts.1 += 1,
            _ => counts.2 += 1,
        }
        counts
    });
    let live = LIVE_BYTES.load(Ordering::Relaxed);
    PEAK_BYTES.fetch_max(live, Ordering::Relaxed);
    println!(
        "{{\"kind\":\"sample\",\"elapsed_seconds\":{:.1},\"window_seconds\":{},\"window_ok\":{},\"total_ok\":{},\"window_errors\":{},\"window_small\":{},\"window_medium\":{},\"window_large\":{},\"p50_us\":{},\"p95_us\":{},\"alloc_live_bytes\":{},\"alloc_peak_bytes\":{},\"rss_kib\":{},\"hwm_kib\":{},\"fd_count\":{},\"socket_fds\":{},\"os_task_count\":{},\"client_tasks\":{},\"peer_requests\":{},\"peer_accepts\":{},\"peer_active_sockets\":{},\"peer_peak_sockets\":{}}}",
        started.elapsed().as_secs_f64(),
        window.as_secs(),
        values.len(),
        successes.load(Ordering::Relaxed),
        window_errors.swap(0, Ordering::Relaxed),
        small,
        medium,
        large,
        p50,
        p95,
        live,
        PEAK_BYTES.load(Ordering::Relaxed),
        proc_status("VmRSS:"),
        proc_status("VmHWM:"),
        fd_count(),
        socket_fd_count(),
        fs::read_dir("/proc/self/task").map_or(0, Iterator::count),
        live_client_tasks,
        peer.requests.load(Ordering::Relaxed),
        peer.accepted.load(Ordering::Relaxed),
        peer.active_sockets.load(Ordering::Relaxed),
        peer.peak_sockets.load(Ordering::Relaxed)
    );
    io::stdout().flush()?;
    Ok(())
}

fn percentile(sorted: &[u64], percentile: usize) -> u64 {
    sorted
        .get(
            sorted
                .len()
                .saturating_mul(percentile)
                .div_ceil(100)
                .saturating_sub(1),
        )
        .copied()
        .unwrap_or(0)
}

fn make_adapter(url: &str) -> Result<OpenAiResponses, BenchError> {
    let profile = VendorProfile::builder()
        .provider("loopback")
        .wire("openai.responses")
        .base_url(url)
        .endpoint(Endpoint::Responses, "responses")
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model("loopback")?;
    OpenAiResponses::new(binding, GenerationCapabilities::default()).map_err(Into::into)
}

fn request(adapter: &OpenAiResponses, text: &str) -> ModelRequest {
    ModelRequest::new(adapter.reference().clone(), vec![Message::user(text)])
}

async fn finish(adapter: &OpenAiResponses, request: ModelRequest) -> Result<(), BenchError> {
    let mut stream = adapter.stream(request).await?;
    let mut complete = false;
    while let Some(event) = stream.next().await {
        complete |= matches!(event?, StreamEvent::Finish(_));
    }
    if !complete {
        return Err("synthetic response omitted terminal event".into());
    }
    Ok(())
}

async fn start_peer() -> Result<Peer, BenchError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let metrics = Arc::new(Metrics::default());
    let server_metrics = Arc::clone(&metrics);
    let (stop, mut stopped) = oneshot::channel();
    let task = tokio::spawn(async move {
        let mut clients = JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut stopped => break,
                accepted = listener.accept() => {
                    let (socket, _) = accepted?;
                    server_metrics.accepted.fetch_add(1, Ordering::Relaxed);
                    clients.spawn(serve(socket, Arc::clone(&server_metrics)));
                }
            }
        }
        clients.abort_all();
        while clients.join_next().await.is_some() {}
        Ok(())
    });
    Ok(Peer {
        url: format!("http://{address}/v1"),
        metrics,
        stop,
        task,
    })
}

async fn stop_peer(peer: Peer) -> Result<(), BenchError> {
    let _ = peer.stop.send(());
    timeout(Duration::from_secs(5), peer.task).await???;
    Ok(())
}

async fn serve(mut socket: TcpStream, metrics: Arc<Metrics>) -> io::Result<()> {
    let active = metrics.active_sockets.fetch_add(1, Ordering::Relaxed) + 1;
    metrics.peak_sockets.fetch_max(active, Ordering::Relaxed);
    let result = async {
        let mut buffered = Vec::with_capacity(2_048);
        while read_request(&mut socket, &mut buffered).await?.is_some() {
            metrics.requests.fetch_add(1, Ordering::Relaxed);
            let body = [CREATED, DELTA, DONE].concat();
            socket.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: keep-alive\r\n\r\n", body.len()).as_bytes()).await?;
            socket.write_all(&body).await?;
            socket.flush().await?;
        }
        Ok(())
    }.await;
    metrics.active_sockets.fetch_sub(1, Ordering::Relaxed);
    result
}

async fn read_request(socket: &mut TcpStream, buffered: &mut Vec<u8>) -> io::Result<Option<usize>> {
    let mut chunk = [0_u8; 8_192];
    let header_end = loop {
        if let Some(end) = buffered
            .windows(HEADER_END.len())
            .position(|window| window == HEADER_END)
        {
            break end + HEADER_END.len();
        }
        let count = socket.read(&mut chunk).await?;
        if count == 0 {
            return Ok(None);
        }
        buffered.extend_from_slice(&chunk[..count]);
    };
    let header = std::str::from_utf8(&buffered[..header_end]).map_err(io::Error::other)?;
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
        let count = socket.read(&mut chunk).await?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated request body",
            ));
        }
        buffered.extend_from_slice(&chunk[..count]);
    }
    buffered.drain(..total);
    Ok(Some(total))
}

fn proc_status(field: &str) -> usize {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix(field)?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
        })
        .unwrap_or(0)
}

fn fd_count() -> usize {
    fs::read_dir("/proc/self/fd").map_or(0, Iterator::count)
}

fn socket_fd_count() -> usize {
    fs::read_dir("/proc/self/fd")
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| fs::read_link(entry.path()).ok())
        .filter(|target| target.to_string_lossy().starts_with("socket:["))
        .count()
}
