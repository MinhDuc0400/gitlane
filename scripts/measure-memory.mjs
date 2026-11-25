#!/usr/bin/env node
// Memory measurement: sums macOS physical footprint over all of an app's processes
// (including WebKit helper processes). Usage:
//   node scripts/measure-memory.mjs gitlane --binary <path> --repo <path> [--settle 60]
//   node scripts/measure-memory.mjs gitkraken
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { sumMB, sumPeakMB, totalsFromFootprintJson } from "./lib/footprint.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

class Fail extends Error {}

// Throws (never process.exit) so every `finally` cleanup runs; main() sets the exit code.
function fail(msg) {
  throw new Fail(msg);
}

function parseArgs(argv) {
  const [mode, ...rest] = argv;
  const opts = { mode, settle: 60 };
  for (let i = 0; i < rest.length; i++) {
    const a = rest[i];
    if (a === "--binary") opts.binary = rest[++i];
    else if (a === "--repo") opts.repo = rest[++i];
    else if (a === "--settle") opts.settle = Number(rest[++i]);
    else fail(`unknown argument: ${a}`);
  }
  return opts;
}

// All processes: { pid, ppid, start (ms), command }
function listProcesses() {
  const out = execFileSync("ps", ["-axo", "pid=,ppid=,lstart=,command="], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  const re = /^\s*(\d+)\s+(\d+)\s+(\w{3} \w{3}\s+\d+ \d+:\d+:\d+ \d+)\s+(.*)$/;
  const procs = [];
  for (const line of out.split("\n")) {
    const m = re.exec(line);
    if (m) procs.push({ pid: +m[1], ppid: +m[2], start: Date.parse(m[3]), command: m[4] });
  }
  return procs;
}

const isWebKitHelper = (p) => /\/com\.apple\.WebKit\.[^/ ]*$/.test(p.command.split(" --")[0]) ||
  p.command.includes("/com.apple.WebKit.");

function descendants(procs, rootPid) {
  const found = new Set([rootPid]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const p of procs) {
      if (!found.has(p.pid) && found.has(p.ppid)) {
        found.add(p.pid);
        grew = true;
      }
    }
  }
  return found;
}

function measure(pids) {
  const tmp = mkdtempSync(join(tmpdir(), "gitlane-fp-"));
  const jsonPath = join(tmp, "footprint.json");
  try {
    const args = ["-j", jsonPath, "-f", "bytes", "--noCategories"];
    for (const pid of pids) args.push("-p", String(pid));
    try {
      execFileSync("/usr/bin/footprint", args, { stdio: ["ignore", "ignore", "pipe"] });
    } catch (e) {
      console.error(`warning: footprint exited non-zero: ${String(e.stderr ?? e.message).trim()}`);
    }
    let json;
    try {
      json = JSON.parse(readFileSync(jsonPath, "utf8"));
    } catch {
      fail("footprint produced no usable output (processes gone, or elevated rights needed?)");
    }
    for (const err of json.errors ?? []) console.error(`warning: footprint error: ${JSON.stringify(err)}`);
    return totalsFromFootprintJson(json);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

function report(label, rows, targetPids) {
  const seen = new Set(rows.map((r) => r.pid));
  for (const pid of targetPids) {
    if (!seen.has(pid)) console.error(`warning: pid ${pid} not measured (exited or not permitted); skipped`);
  }
  if (rows.length === 0) fail(`no processes measured for ${label}`);
  console.log(`\n${label}`);
  console.log("pid".padEnd(8) + "name".padEnd(48) + "MiB".padStart(10) + "PEAK MiB".padStart(10));
  for (const r of [...rows].sort((a, b) => b.bytes - a.bytes)) {
    console.log(
      String(r.pid).padEnd(8) + r.name.slice(0, 46).padEnd(48) + (r.bytes / 1048576).toFixed(1).padStart(10) +
        (r.peakBytes / 1048576).toFixed(1).padStart(10),
    );
  }
  console.log(`TOTAL ${sumMB(rows)} MiB (${rows.length} processes)`);
  console.log(`PEAK TOTAL ${sumPeakMB(rows)} MiB (upper bound: sum of per-process peaks, which may not coincide)`);
}

async function runGitlane(opts) {
  if (!opts.binary || !opts.repo) fail("usage: gitlane --binary <path> --repo <path> [--settle 60]");
  if (!Number.isFinite(opts.settle) || opts.settle < 0) fail("--settle must be a non-negative number");
  const binary = resolve(opts.binary);
  const repo = resolve(opts.repo.replace(/^~(?=\/|$)/, process.env.HOME));

  const before = new Set(listProcesses().filter(isWebKitHelper).map((p) => p.pid));
  const dataDir = mkdtempSync(join(tmpdir(), "gitlane-data-"));
  const launchedAt = Date.now();
  const child = spawn(binary, [repo], {
    env: { ...process.env, GITLANE_DATA_DIR: dataDir },
    stdio: ["ignore", "pipe", "inherit"],
  });
  // The app prints `GITLANE_PERF <name>=<ms>` lines to stdout; keep them for the report.
  const perfLines = [];
  let pending = "";
  child.stdout.on("data", (chunk) => {
    pending += chunk;
    const lines = pending.split("\n");
    pending = lines.pop();
    for (const line of lines) if (line.startsWith("GITLANE_PERF ")) perfLines.push(line.trimEnd());
  });
  child.stdout.on("end", () => {
    if (pending.startsWith("GITLANE_PERF ")) perfLines.push(pending.trimEnd());
  });
  let exited = false;
  child.on("exit", () => (exited = true));
  // Spawn failure and SIGINT/SIGTERM both reject this, so the finally below always cleans up.
  const interrupt = new Promise((_, reject) => {
    child.on("error", (e) => {
      exited = true;
      reject(new Fail(`could not launch ${binary}: ${e.message}`));
    });
    // First signal (either kind) rejects so the finally cleans up; a second one, whichever
    // signal it is, kills the app and leaves at once.
    let signals = 0;
    const onSignal = (sig) => {
      if (++signals === 1) return reject(new Fail(`interrupted by ${sig}`));
      child.kill("SIGKILL");
      try {
        rmSync(dataDir, { recursive: true, force: true });
      } catch {}
      process.exit(130);
    };
    process.on("SIGINT", onSignal);
    process.on("SIGTERM", onSignal);
  });
  interrupt.catch(() => {});

  try {
    console.log(`launched pid ${child.pid}; settling ${opts.settle}s ...`);
    console.error(
      "warning: other apps starting WebKit views during the settle window could be miscounted.",
    );
    let settleTimer;
    const settled = new Promise((r) => (settleTimer = setTimeout(r, opts.settle * 1000)));
    try {
      await Promise.race([settled, interrupt]);
    } finally {
      clearTimeout(settleTimer);
    }
    if (exited) fail("app exited before measurement");

    const procs = listProcesses();
    const tree = descendants(procs, child.pid);
    const targets = procs.filter(
      (p) =>
        tree.has(p.pid) ||
        (isWebKitHelper(p) && !before.has(p.pid) && p.start >= launchedAt - 2000),
    );
    const pids = targets.map((p) => p.pid);
    if (pids.length === 0) fail("no target processes found");
    report(`Gitlane on ${repo}`, measure(pids), pids);
    console.log(perfLines.length ? perfLines.join("\n") : "no GITLANE_PERF lines seen");
  } finally {
    if (!exited) {
      child.kill("SIGTERM");
      for (let i = 0; i < 50 && !exited; i++) await sleep(100);
      if (!exited) child.kill("SIGKILL");
    }
    rmSync(dataDir, { recursive: true, force: true });
  }
}

function runGitkraken() {
  console.log("Reminder: only ~/code/team-repo should be open in GitKraken for a like-for-like comparison.");
  const pids = listProcesses()
    .filter((p) => /^\/[^ ]*\/GitKraken\.app\//.test(p.command))
    .map((p) => p.pid);
  if (pids.length === 0) fail("no running GitKraken processes found");
  report("GitKraken", measure(pids), pids);
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.mode === "gitlane") await runGitlane(opts);
  else if (opts.mode === "gitkraken") runGitkraken();
  else fail("usage: measure-memory.mjs gitlane|gitkraken [...]");
}

try {
  await main();
} catch (e) {
  console.error(`error: ${e instanceof Fail ? e.message : (e?.stack ?? e)}`);
  process.exitCode = 1;
}
