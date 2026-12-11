#!/usr/bin/env python3
"""Run two opt-in public SDK microbenchmarks offline; no benchmark timing gates."""
import argparse
import csv
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
from hashlib import sha256
import json
import os
from pathlib import Path
import platform
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[2]
CASES = (
    ("norte-core", "batch_preflight", "compare_batch_host_preflight"),
    ("norte-http", "sse_throughput", "parse_valid_sse_in_chunks"),
)
CLOCK = "local_microbenchmark"


@dataclass(frozen=True)
class Sample:
    case: str
    variant: str
    records: int
    input_bytes: int
    round: int
    position: int
    elapsed_ns: int
    chunk_bytes: int | None = None
    chunks: int | None = None
    cumulative_buffered_bytes: int | None = None
    max_single_output_vec_capacity_bytes: int | None = None


def output(cmd, env):
    return subprocess.run(cmd, cwd=ROOT, env=env, text=True, stdout=subprocess.PIPE, check=True).stdout


def digest(path):
    with path.open("rb") as source:
        checksum = sha256()
        for block in iter(lambda: source.read(1 << 20), b""):
            checksum.update(block)
        return checksum.hexdigest()


def parse(binary_name, result):
    if "test result: ok. 1 passed;" not in result:
        raise ValueError(f"{binary_name}: expected one successful probe")
    samples = []
    for line in result.splitlines():
        # Libtest may prefix the first (header) line with the test name.
        if not line[:1].isdigit():
            continue
        cells = line.split(",")
        if binary_name == "batch_preflight":
            size, trial, first, buffered, counted, total, peak, zero = cells
            if first not in ("true", "false") or zero != "0":
                raise ValueError("unrecognized Batch probe row")
            for label, elapsed, pos, allocated, capacity in (
                ("buffered", buffered, int(first == "false"), int(total), int(peak)),
                ("counted", counted, int(first == "true"), 0, 0),
            ):
                samples.append(Sample("batch_host_preflight", label, int(size), int(total),
                                      int(trial), pos, int(elapsed), cumulative_buffered_bytes=allocated,
                                      max_single_output_vec_capacity_bytes=capacity))
        else:
            chunk, trial, pos, records, chunks, size, elapsed = map(int, cells)
            if chunks != (size + chunk - 1) // chunk:
                raise ValueError("SSE chunk count does not match input")
            samples.append(Sample("sse_parser", "decode", records, size, trial, pos, elapsed, chunk, chunks))
    return samples


def summarize(samples):
    groups = {}
    for s in samples:
        if min(s.records, s.input_bytes, s.elapsed_ns) <= 0:
            raise ValueError("missing work or elapsed time")
        groups.setdefault((s.case, s.variant, s.records, s.chunk_bytes), []).append(s)
    expected = {("batch_host_preflight", v, n, None) for v in ("buffered","counted") for n in (1,100,1000)}
    expected.update(("sse_parser","decode",2048,c) for c in (64,4096))
    if groups.keys() != expected:
        raise ValueError("missing or unexpected workload group")
    rows = []
    for (case, variant, n, chunk), group in groups.items():
        if sorted(s.round for s in group) != list(range(7)) or len({s.input_bytes for s in group}) != 1:
            raise ValueError("incomplete or inconsistent rounds")
        first_on_even = variant == "buffered" or chunk == 64
        if any(s.position != (s.round % 2 if first_on_even else 1 - s.round % 2) for s in group):
            raise ValueError("unexpected paired execution order")
        ns = [s.elapsed_ns for s in group]
        mid = median(ns)
        size = group[0].input_bytes
        rows.append(dict(case=case, variant=variant, records=n, chunk_bytes=chunk, input_bytes=size,
                         trials=len(ns), min_ns=min(ns), median_ns=mid, max_ns=max(ns),
                         mad_ns=median(abs(x - mid) for x in ns),
                         records_per_s=n * 1e9 / mid, bytes_per_s=size * 1e9 / mid))
    return rows


def snapshot(env):
    sha = output(["git","rev-parse","HEAD"], env).strip()
    dirty = bool(output(["git","status","--porcelain","--untracked-files=normal"], env))
    return sha, dirty


def inputs():
    paths = [ROOT/"Cargo.toml", ROOT/"Cargo.lock", Path(__file__).resolve()]
    for package, name, _ in CASES:
        crate = ROOT/package
        paths += [crate/"Cargo.toml", crate/"tests"/f"{name}.rs", *sorted((crate/"src").rglob("*.rs"))]
    result = sha256()
    for path in paths:
        result.update(path.relative_to(ROOT).as_posix().encode() + b"\0" + bytes.fromhex(digest(path)))
    return result.hexdigest()


def write_report(folder, manifest, samples, summaries):
    (folder/"run.manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf8")
    with (folder/"samples.jsonl").open("w",encoding="utf8") as f:
        for sample in samples:
            f.write(json.dumps({"kind":"sample","at":manifest["finished"],"data":asdict(sample)})+"\n")
    with (folder/"summary.csv").open("w",newline="",encoding="utf8") as f:
        csvout = csv.DictWriter(f, fieldnames=summaries[0].keys())
        csvout.writeheader()
        csvout.writerows(summaries)
    lines = ["# SDK local microbenchmarks", "", f"Source: `{manifest['commit']}` (dirty: {manifest['dirty']}). "
             f"Profile: `{manifest['profile']}`; compiler: `{manifest['rustc'].splitlines()[0]}`.", "",
             "Seven paired rounds; rates use median wall duration. Binary compile, corpus construction, warm-up, "
             "network and report I/O are excluded. Min/max and raw rounds are in the accompanying CSV/JSONL.", "",
             "| Workload | Variant | Records | Chunk B | Bytes processed | Median µs | MAD µs | Records/s |",
             "|---|---|---:|---:|---:|---:|---:|---:|"]
    for r in summaries:
        lines.append(f"| {r['case']} | {r['variant']} | {r['records']} | {r['chunk_bytes'] or 'n/a'} | "
                     f"{r['input_bytes']} | {r['median_ns']/1000:.2f} | {r['mad_ns']/1000:.2f} | {r['records_per_s']:.0f} |")
    lines += ["", "Batch bytes are encoded source size, not process RSS or total allocation. SSE bytes are wire-format "
              "input in memory, not network throughput. No provider, model inference, or loopback transport measured."]
    (folder/"report.md").write_text("\n".join(lines)+"\n",encoding="utf8")


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--toolchain",default="1.99.1", help="installed Rustup toolchain")
    parser.add_argument("--profile",choices=("test","release"),default="test")
    parser.add_argument("--out",type=Path,help="new directory; defaults below target/sdk-micro")
    args=parser.parse_args()
    # Cargo needs its existing offline cache. Do not forward application credentials,
    # ambient rustflags or arbitrary environment values to the probes or provenance.
    env={k:os.environ[k] for k in ("PATH","HOME","USERPROFILE","CARGO_HOME","RUSTUP_HOME","CARGO_TARGET_DIR",
                                  "TMPDIR","TEMP","TMP","SYSTEMROOT") if k in os.environ}
    profile_env=f"CARGO_PROFILE_{args.profile.upper()}"
    env.update({"CARGO_INCREMENTAL":"0","CARGO_NET_OFFLINE":"true","RUSTUP_AUTO_INSTALL":"0",
                profile_env+"_DEBUG":"0",profile_env+"_OPT_LEVEL":"3" if args.profile=="release" else "0"})
    rust=["rustup","run",args.toolchain]
    started=datetime.now(timezone.utc)
    folder=(args.out or ROOT/"target/sdk-micro"/started.strftime("%Y%m%dT%H%M%S%fZ")).resolve()
    if folder.exists():
        parser.error("output directory already exists")
    sha,dirty=snapshot(env)
    tree=inputs()
    compiler=output(rust+["rustc","-vV"],env).strip()
    binaries=[]
    for package, name, test in CASES:
        build=rust+["cargo","test","--offline","--locked","-j1","--profile",args.profile,
                    "-p",package,"--test",name,"--no-run","--message-format=json-render-diagnostics"]
        messages=(json.loads(line) for line in output(build,env).splitlines())
        paths=[Path(m["executable"]) for m in messages if m.get("reason")=="compiler-artifact"
               and m["target"]["name"]==name and m.get("executable")]
        if len(paths)!=1:
            raise ValueError(f"expected one executable: {name}")
        binaries.append((name,test,paths[0],build))
    samples=[]
    for name,test,path,_ in binaries:
        samples+=parse(name,output([str(path),test,"--exact","--ignored","--nocapture","--test-threads=1"],env))
    summaries=summarize(samples)
    if (sha,dirty)!=snapshot(env) or tree!=inputs():
        raise RuntimeError("sources changed during measurement; run again on a stable tree")
    finished=datetime.now(timezone.utc)
    manifest=dict(schema="norte.bench.manifest/1",measurement_schema="norte.sdk_micro/1",
                  benchmark="sdk-micro",mode=CLOCK,started=started.isoformat(),finished=finished.isoformat(),
                  commit=sha,dirty=dirty,rustc=compiler,cargo=output(rust+["cargo","--version"],env).strip(),
                  profile=args.profile,requested_opt_level=env[profile_env+"_OPT_LEVEL"],debug_info=0,incremental=False,
                  platform=dict(os=platform.system(),kernel=platform.release(),arch=platform.machine()),
                  route=None,env={},argv=sys.argv[1:],sampling="1 warm-up per variant, then 7 paired alternating rounds",
                  lock_sha256=digest(ROOT/"Cargo.lock"),measured_sources_sha256=tree,
                  binaries={name:dict(sha256=digest(path),build=build,test=test) for name,test,path,build in binaries})
    folder.parent.mkdir(parents=True,exist_ok=True)
    with TemporaryDirectory(dir=folder.parent) as tmp:
        write_report(Path(tmp),manifest,samples,summaries)
        Path(tmp).rename(folder)
    print(folder/"report.md")


if __name__ == "__main__":
    main()
