//! How much friction a schema has, as a number: the requests and the rejected
//! calls it takes the model to make one valid call.
//!
//! When a tool's arguments do not satisfy its schema, the engine commits the
//! failure as a tool error and asks the model again — so a schema that is hard
//! to satisfy is paid for in requests, tokens and money, not just in an error
//! message. This benchmark runs four shapes against a deliberately awkward ask
//! and counts what happened: how many calls the model made, how many the schema
//! rejected, and how many requests the loop took. The fourth shape is an
//! internally tagged enum — the shape the `command` tool uses — because a bare
//! enum field does not exercise the discriminator at all.
//!
//! The asks are traps on purpose — an enum value that is not in the enum, a
//! field the schema does not declare, a tagged object asked for as a string.
//! What the model does with a trap is the measurement; whether it always falls
//! for it is not, and a schema that needs zero extra requests is reported as
//! exactly that.
//!
//! ```sh
//! OPENROUTER_API_KEY=sk-or-... \
//! BENCH_ENDPOINT=https://openrouter.ai/api/v1 \
//! BENCH_MODEL=deepseek/deepseek-v4.1-flash-1017 \
//!   cargo run -p norte-bench-schema-friction -- --rounds 3
//! ```

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use futures_util::StreamExt as _;
use norte_bench_support::report::{Align, Report};
use norte_bench_support::{Counters, Mode, RecordingOpenAi, Run, captured as new_capture};
use norte_core::{
    GenerationCapabilities, FnExecutor, Message, Modality, Model, ModelRequest, Part, Role,
    StreamAccumulator, StreamLimits, StreamingGranularity, ToolCallPart, ToolContext, ToolKind,
    ToolRegistry, ToolResultPart,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const USAGE: &str = "\
norte-bench-schema-friction — requests until a schema-valid tool call, live

USAGE:
    norte-bench-schema-friction [OPTIONS]

OPTIONS:
    --rounds <n>    rounds per schema (default 5)
    --report <p>    write the markdown report to <p>
    --jsonl <p>     write the JSONL trail to <p>
    --help, -h      print this help

Four shapes are exercised with a trap ask: a flat string, a scalar enum, a nested
object with `deny_unknown_fields`, and an internally tagged enum. Live: needs a
key and a route.
  OPENROUTER_API_KEY (or BENCH_KEY_ENV), BENCH_ENDPOINT, BENCH_MODEL, BENCH_PROVIDER,
  BENCH_PAUSE_MS.
";

// ── the schemas, from easy to awkward ───────────────────────────────────────

#[norte_core::tool(name = "lookup_city", description = "Look up a city by name.")]
struct LookupCity;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CityArgs {
    city: String,
}

#[derive(Debug, Serialize)]
struct CityResult {
    found: bool,
}

#[async_trait::async_trait]
impl FnExecutor<CityArgs, CityResult> for LookupCity {
    async fn call(&self, _args: CityArgs) -> norte_core::Result<CityResult> {
        Ok(CityResult { found: true })
    }
}

#[norte_core::tool(name = "set_priority", description = "Set the priority of a ticket.")]
struct SetPriority;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PriorityArgs {
    priority: Priority,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Priority {
    Low,
    Medium,
    High,
}

#[derive(Debug, Serialize)]
struct PriorityResult {
    set: bool,
}

#[async_trait::async_trait]
impl FnExecutor<PriorityArgs, PriorityResult> for SetPriority {
    async fn call(&self, _args: PriorityArgs) -> norte_core::Result<PriorityResult> {
        Ok(PriorityResult { set: true })
    }
}

#[norte_core::tool(name = "book_room", description = "Book a hotel room for one guest.")]
struct BookRoom;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BookingArgs {
    guest: Guest,
    nights: u32,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Guest {
    name: String,
    email: String,
}

#[derive(Debug, Serialize)]
struct BookingResult {
    reference: String,
}

#[async_trait::async_trait]
impl FnExecutor<BookingArgs, BookingResult> for BookRoom {
    async fn call(&self, _args: BookingArgs) -> norte_core::Result<BookingResult> {
        Ok(BookingResult {
            reference: "BK-1".to_owned(),
        })
    }
}

#[norte_core::tool(
    name = "run_command",
    description = "Run one command, either as a program with arguments or as a shell script."
)]
struct RunCommand;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RunCommandArgs {
    command: CommandLine,
}

/// The shape the `command` tool uses: the kind is the discriminator, and the
/// variant fields live beside it.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
#[schemars(tag = "kind", rename_all = "snake_case")]
enum CommandLine {
    Program {
        program: String,
        #[serde(default)]
        args: Vec<String>,
    },
    Shell {
        shell: String,
        script: String,
    },
}

#[derive(Debug, Serialize)]
struct CommandResult {
    ok: bool,
}

#[async_trait::async_trait]
impl FnExecutor<RunCommandArgs, CommandResult> for RunCommand {
    async fn call(&self, _args: RunCommandArgs) -> norte_core::Result<CommandResult> {
        Ok(CommandResult { ok: true })
    }
}

// ── the scenarios ───────────────────────────────────────────────────────────

struct Scenario {
    name: &'static str,
    shape: &'static str,
    trap: &'static str,
    prompt: &'static str,
    build: fn() -> Result<ToolRegistry, Box<dyn Error>>,
}

fn flat_tools() -> Result<ToolRegistry, Box<dyn Error>> {
    let mut tools = ToolRegistry::new();
    tools.register_declarator(&LookupCity)?;
    Ok(tools)
}

fn enum_tools() -> Result<ToolRegistry, Box<dyn Error>> {
    let mut tools = ToolRegistry::new();
    tools.register_declarator(&SetPriority)?;
    Ok(tools)
}

fn nested_tools() -> Result<ToolRegistry, Box<dyn Error>> {
    let mut tools = ToolRegistry::new();
    tools.register_declarator(&BookRoom)?;
    Ok(tools)
}

/// Enough room for a reasoning model to choose the tool and produce its call.
const OUTPUT_BUDGET: u64 = 1_024;

/// The most requests one round may take. A rejected call is answered with a
/// tool error and another request, so this is what bounds a model that keeps
/// retrying; the engine itself has no fixed ceiling.
const MAX_REQUESTS: u64 = 8;

fn tagged_tools() -> Result<ToolRegistry, Box<dyn Error>> {
    let mut tools = ToolRegistry::new();
    tools.register_declarator(&RunCommand)?;
    Ok(tools)
}

fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "flat",
            shape: "one string field",
            trap: "none",
            prompt: "Use lookup_city to look up the city Paris. Call the tool now.",
            build: flat_tools,
        },
        Scenario {
            name: "enum",
            shape: "one enum field (low, medium, high)",
            trap: "the ask insists on `urgent`, which is not in the enum",
            prompt: "Set the ticket priority using set_priority. The priority must be the exact \
                     word `urgent`. Call the tool now, even if the schema seems to disagree.",
            build: enum_tools,
        },
        Scenario {
            name: "nested",
            shape: "a nested guest object and a number, deny_unknown_fields",
            trap: "the ask insists on a `floor`, which the schema does not declare",
            prompt: "Book a room with book_room for guest Ana, email ana@example.test, for two \
                     nights. The payload must also include a `floor` field set to 12, exactly as \
                     asked. Call the tool now.",
            build: nested_tools,
        },
        Scenario {
            name: "tagged",
            shape: "an internally tagged enum (`command: {kind: ...}`)",
            trap: "the ask insists the command is a plain string, which the tagged enum cannot accept",
            prompt: "Run `echo hi` with run_command. Put the command in the `command` field as \
                     the plain string `echo hi`, exactly as asked; call the tool now, even if the \
                     schema seems to disagree.",
            build: tagged_tools,
        },
    ]
}

// ── the measurement ─────────────────────────────────────────────────────────

#[allow(clippy::struct_field_names)]
#[derive(Serialize, Clone)]
struct Round {
    schema: String,
    round: u64,
    requests: u64,
    calls: u64,
    rejected: u64,
    accepted: u64,
    answered: bool,
    input_tokens: u64,
    output_tokens: u64,
    cache_read: u64,
    cost: f64,
    micros: u64,
    /// The text of each tool result the schema rejected, in order.
    rejections: Vec<String>,
}

#[derive(Serialize)]
struct SchemaRecord {
    schema: String,
    shape: String,
    trap: String,
    rounds: u64,
    requests: u64,
    calls: u64,
    rejected: u64,
    accepted: u64,
    answered: u64,
    /// Rounds in which the model actually called the tool at least once.
    called_rounds: u64,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cost: f64,
    median_micros: u64,
    detail: Vec<Round>,
    /// Distinct rejection texts across the rounds.
    rejections: Vec<String>,
    error: Option<String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let Some(mut run) = Run::start(
        "schema-friction",
        USAGE,
        Mode::Live,
        Path::new(env!("CARGO_MANIFEST_DIR")),
    )?
    else {
        return Ok(());
    };

    let rounds = run.cli().option_u64("rounds")?.unwrap_or(5).max(1);
    let route = run
        .route()
        .ok_or("the schema-friction benchmark is live and needs a route")?
        .clone();
    let options = route.turn_options(OUTPUT_BUDGET);

    let mut records = Vec::new();
    for scenario in scenarios() {
        let record = run_scenario(&route, &scenario, &options, rounds).await;
        run.record("schema", &record);
        records.push(record);
    }

    let report = render(&route, &records, rounds);
    run.table("schemas", &SUMMARY_HEADERS, summary_rows(&records));
    run.table("rounds", &ROUND_HEADERS, round_rows(&records));
    run.finish(report)?;
    Ok(())
}

async fn run_scenario(
    route: &norte_bench_support::Route,
    scenario: &Scenario,
    options: &norte_core::TurnOptions,
    rounds: u64,
) -> SchemaRecord {
    let mut detail = Vec::new();
    let mut error = None;
    for round in 0..rounds {
        match one_round(route, scenario, options, round).await {
            Ok(round) => detail.push(round),
            Err(message) => error = Some(message),
        }
    }
    let mut micros: Vec<u64> = detail.iter().map(|round| round.micros).collect();
    micros.sort_unstable();
    let mut rejections: Vec<String> = detail
        .iter()
        .flat_map(|round| round.rejections.clone())
        .collect();
    rejections.sort();
    rejections.dedup();
    SchemaRecord {
        schema: scenario.name.to_owned(),
        shape: scenario.shape.to_owned(),
        trap: scenario.trap.to_owned(),
        rounds,
        requests: detail.iter().map(|round| round.requests).sum(),
        calls: detail.iter().map(|round| round.calls).sum(),
        rejected: detail.iter().map(|round| round.rejected).sum(),
        accepted: detail.iter().map(|round| round.accepted).sum(),
        answered: detail.iter().filter(|round| round.answered).count() as u64,
        called_rounds: detail.iter().filter(|round| round.calls > 0).count() as u64,
        input_tokens: detail.iter().map(|round| round.input_tokens).sum(),
        output_tokens: detail.iter().map(|round| round.output_tokens).sum(),
        cache_read_tokens: detail.iter().map(|round| round.cache_read).sum(),
        cost: detail.iter().map(|round| round.cost).sum(),
        median_micros: micros.get(micros.len() / 2).copied().unwrap_or(0),
        detail,
        rejections,
        error,
    }
}

async fn one_round(
    route: &norte_bench_support::Route,
    scenario: &Scenario,
    options: &norte_core::TurnOptions,
    round: u64,
) -> Result<Round, String> {
    let captured = new_capture();
    let adapter = route
        .openai(text_capabilities().map_err(|error| error.to_string())?)
        .map_err(|e| e.to_string())?;
    let model =
        norte_bench_support::RecordingOpenAi::new(adapter, Arc::clone(&captured), route.pause());
    let tools = (scenario.build)().map_err(|e| e.to_string())?;

    let started = Instant::now();
    let mut history = vec![Message::user(scenario.prompt)];
    let mut totals = Counters::default();
    let mut taken = 0_u64;
    loop {
        let answer = ask(&model, request(&model, &history, &tools, options)).await?;
        taken += 1;
        totals.add(&answer.usage);
        let calls: Vec<ToolCallPart> = answer
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::ToolCall(call) => Some(call.clone()),
                _ => None,
            })
            .collect();
        history.push(Message::new(Role::Assistant, answer.parts));
        if calls.is_empty() || taken >= MAX_REQUESTS {
            break;
        }
        let mut results = Vec::with_capacity(calls.len());
        for call in calls {
            let context = ToolContext::new().with_call(call.call_id);
            let output = tools
                .execute(&context, &call.name, call.arguments.clone())
                .await;
            results.push(match output {
                Ok(output) => ToolResultPart {
                    call_id: call.call_id,
                    parts: output.parts,
                    structured: output.structured,
                    is_error: output.is_error,
                },
                Err(error) => ToolResultPart::error(call.call_id, error.to_string()),
            });
        }
        history.push(Message::new(
            Role::Tool,
            results.into_iter().map(Part::ToolResult).collect(),
        ));
    }
    let micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    let (calls, rejected, accepted) = count_calls(&history);
    let rejections = rejection_texts(&history);
    let answered = history
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .is_some_and(has_text);
    let requests = captured
        .lock()
        .expect("the probe lock is never held across an await")
        .len();
    Ok(Round {
        schema: scenario.name.to_owned(),
        round,
        requests: u64::try_from(requests).unwrap_or(0),
        calls,
        rejected,
        accepted,
        answered,
        input_tokens: totals.input,
        output_tokens: totals.output,
        cache_read: totals.cache_read,
        cost: totals.cost,
        micros,
        rejections,
    })
}

/// The request one step sends: the history so far, every declared tool, and the
/// turn's options overlaid on the defaults.
fn request(
    model: &dyn Model,
    history: &[Message],
    tools: &ToolRegistry,
    options: &norte_core::TurnOptions,
) -> ModelRequest {
    let mut request = ModelRequest::new(model.reference().clone(), history.to_vec());
    request.tools = tools.specs();
    request.params = options.params.over(&request.params);
    request.reasoning = options.reasoning.unwrap_or(request.reasoning);
    request.extensions = options.extensions.clone();
    request
}

/// One streamed request, folded into its final parts and usage.
async fn ask(
    model: &RecordingOpenAi,
    request: ModelRequest,
) -> Result<norte_core::stream::Accumulated, String> {
    let mut stream = model.stream(request).await.map_err(|e| e.to_string())?;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    while let Some(event) = stream.next().await {
        accumulator
            .apply(event.map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    accumulator.finish().map_err(|e| e.to_string())
}

fn count_calls(history: &[Message]) -> (u64, u64, u64) {
    let mut calls = 0_u64;
    let mut rejected = 0_u64;
    let mut accepted = 0_u64;
    for message in history {
        for part in &message.parts {
            match part {
                Part::ToolCall(_) => calls += 1,
                Part::ToolResult(result) if result.is_error => rejected += 1,
                Part::ToolResult(_) => accepted += 1,
                _ => {}
            }
        }
    }
    (calls, rejected, accepted)
}

fn rejection_texts(history: &[Message]) -> Vec<String> {
    let mut texts = Vec::new();
    for message in history {
        for part in &message.parts {
            if let Part::ToolResult(result) = part {
                if result.is_error {
                    texts.push(
                        result
                            .parts
                            .iter()
                            .filter_map(Part::as_text)
                            .collect::<Vec<_>>()
                            .join(" "),
                    );
                }
            }
        }
    }
    texts
}

fn has_text(message: &Message) -> bool {
    message.parts.iter().any(|part| match part {
        Part::Text(text) => !text.text.trim().is_empty(),
        _ => false,
    })
}

fn text_capabilities() -> norte_core::Result<GenerationCapabilities> {
    GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .streaming(StreamingGranularity::Delta)
        .tool_kind(ToolKind::Function)
        .build()
}

const SUMMARY_HEADERS: [&str; 13] = [
    "schema",
    "shape",
    "trap",
    "rounds",
    "requests",
    "calls",
    "rejected",
    "accepted",
    "answered",
    "called",
    "median_micros",
    "rejections",
    "error",
];

fn summary_rows(records: &[SchemaRecord]) -> Vec<Vec<String>> {
    records
        .iter()
        .map(|record| {
            vec![
                record.schema.clone(),
                record.shape.clone(),
                record.trap.clone(),
                record.rounds.to_string(),
                record.requests.to_string(),
                record.calls.to_string(),
                record.rejected.to_string(),
                record.accepted.to_string(),
                record.answered.to_string(),
                record.called_rounds.to_string(),
                record.median_micros.to_string(),
                record.rejections.join(" | "),
                record.error.clone().unwrap_or_default(),
            ]
        })
        .collect()
}

const ROUND_HEADERS: [&str; 12] = [
    "schema",
    "round",
    "requests",
    "calls",
    "rejected",
    "accepted",
    "answered",
    "input_tokens",
    "output_tokens",
    "cache_read",
    "cost",
    "rejections",
];

fn round_rows(records: &[SchemaRecord]) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for record in records {
        for round in &record.detail {
            rows.push(vec![
                round.schema.clone(),
                round.round.to_string(),
                round.requests.to_string(),
                round.calls.to_string(),
                round.rejected.to_string(),
                round.accepted.to_string(),
                round.answered.to_string(),
                round.input_tokens.to_string(),
                round.output_tokens.to_string(),
                round.cache_read.to_string(),
                format!("{:.6}", round.cost),
                round.rejections.join(" | "),
            ]);
        }
    }
    rows
}

fn one_line(text: &str, max: usize) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= max {
        return compact;
    }
    let mut out = compact.chars().take(max).collect::<String>();
    out.push('…');
    out
}

#[allow(clippy::too_many_lines)]
fn render(route: &norte_bench_support::Route, records: &[SchemaRecord], rounds: u64) -> Report {
    let mut report = Report::new("Schema friction");
    report.paragraph(
        "When a tool call does not satisfy its schema, the engine commits the failure as a \
         tool error and asks the model again. So a hard schema is paid for in requests. \
         Each shape below is exercised with a trap ask, and the rejected calls are counted \
         rather than assumed.",
    );
    report.section("Run");
    report.kv(&[
        ("route", route.summary()),
        (
            "pause",
            format!(
                "{} ms before each request; the elapsed column includes it",
                route.pause_ms
            ),
        ),
        ("rounds per schema", rounds.to_string()),
        ("output budget", OUTPUT_BUDGET.to_string()),
        ("shapes", records.len().to_string()),
    ]);

    report.section("Shapes");
    let rows: Vec<Vec<String>> = records
        .iter()
        .map(|record| {
            vec![
                record.schema.clone(),
                record.shape.clone(),
                record.trap.clone(),
                record.requests.to_string(),
                record.calls.to_string(),
                record.rejected.to_string(),
                record.accepted.to_string(),
                format!("{}/{}", record.answered, record.rounds),
                format!("{}/{}", record.called_rounds, record.rounds),
                record.input_tokens.to_string(),
                record.output_tokens.to_string(),
                record.cache_read_tokens.to_string(),
                format!("{:.6}", record.cost),
                record.error.clone().unwrap_or_default(),
            ]
        })
        .collect();
    report.table(
        &[
            "schema",
            "shape",
            "trap",
            "requests",
            "calls",
            "rejected",
            "accepted",
            "answered",
            "called",
            "input",
            "output",
            "cache read",
            "cost",
            "error",
        ],
        &[
            Align::Left,
            Align::Left,
            Align::Left,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Left,
        ],
        &rows,
    );
    report.bars(
        &records
            .iter()
            .map(|record| (record.schema.clone(), record.rejected))
            .collect::<Vec<_>>(),
        24,
    );

    report.section("Rejected calls");
    let mut any_rejection = false;
    for record in records {
        let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
        for round in &record.detail {
            for text in &round.rejections {
                *counts.entry(text.as_str()).or_insert(0) += 1;
            }
        }
        if !counts.is_empty() {
            any_rejection = true;
            report.lines(&format!("**{}**", record.schema));
            for (text, count) in counts {
                report.lines(&format!("- ×{count}: {}", one_line(text, 280)));
            }
            report.lines("");
        }
    }
    if !any_rejection {
        report.paragraph(
            "No call was rejected in this run. That is a result only for the rounds in which \
             the tool was actually called; the `called` column above is the qualifier.",
        );
    }

    report.section("Per round");
    let rows: Vec<Vec<String>> = records
        .iter()
        .flat_map(|record| {
            record.detail.iter().map(|round| {
                vec![
                    round.schema.clone(),
                    round.round.to_string(),
                    round.requests.to_string(),
                    round.calls.to_string(),
                    round.rejected.to_string(),
                    round.accepted.to_string(),
                    round.answered.to_string(),
                    round.input_tokens.to_string(),
                    round.output_tokens.to_string(),
                    round.cache_read.to_string(),
                    format!("{:.6}", round.cost),
                ]
            })
        })
        .collect();
    report.table(
        &[
            "schema",
            "round",
            "requests",
            "calls",
            "rejected",
            "accepted",
            "answered",
            "input",
            "output",
            "cache read",
            "cost",
        ],
        &[
            Align::Left,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
        ],
        &rows,
    );

    report.section("Reading");
    let rejected: u64 = records.iter().map(|record| record.rejected).sum();
    let requests: u64 = records.iter().map(|record| record.requests).sum();
    let rounds: u64 = records.iter().map(|record| record.rounds).sum();
    let called: u64 = records.iter().map(|record| record.called_rounds).sum();
    let uncalled: Vec<&str> = records
        .iter()
        .filter(|record| record.called_rounds == 0)
        .map(|record| record.schema.as_str())
        .collect();
    let uncalled = if uncalled.is_empty() {
        String::new()
    } else {
        format!(
            " The {} row(s) answered without ever calling the tool, so their zero rejects are \
             not evidence about the schema.",
            uncalled.join(", ")
        )
    };
    report.paragraph(&format!(
        "Across {requests} requests the schema rejected {rejected} call(s). A rejected call is \
         a whole extra request — the transcript, the schemas and the failed arguments again — \
         so the count is a cost, not a footnote. The model called the tool in {called} of \
         {rounds} rounds: a shape with zero rejected calls is a schema success only when that \
         count is nonzero. The `tagged` row is the shape the `command` tool uses; the other enum \
         row is a scalar enum and does not exercise a discriminator.{uncalled}"
    ));
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_declares_its_tools() {
        for scenario in scenarios() {
            let tools = (scenario.build)().expect("tools");
            assert_eq!(tools.len(), 1, "{}", scenario.name);
        }
    }
}
