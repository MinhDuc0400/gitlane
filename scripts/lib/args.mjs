// Argument parsing for scripts/measure-memory.mjs (kept apart so it can be unit-tested).

/** Splits `<sha>:<path>` at the first colon; null unless both parts are non-empty. */
export function parsePeakDiff(value) {
  const i = typeof value === "string" ? value.indexOf(":") : -1;
  if (i <= 0 || i === value.length - 1) return null;
  return { sha: value.slice(0, i), path: value.slice(i + 1) };
}

/** `argv` is process.argv minus node and the script. Throws Error on a bad argument. */
export function parseArgs(argv) {
  const [mode, ...rest] = argv;
  const opts = { mode, settle: 60 };
  const value = (i, flag) => {
    if (i >= rest.length) throw new Error(`${flag} needs a value`);
    return rest[i];
  };
  for (let i = 0; i < rest.length; i++) {
    const a = rest[i];
    if (a === "--binary") opts.binary = value(++i, a);
    else if (a === "--repo") opts.repo = value(++i, a);
    else if (a === "--settle") opts.settle = Number(value(++i, a));
    else if (a === "--peak-diff") {
      const raw = value(++i, a);
      opts.peakDiff = parsePeakDiff(raw);
      if (!opts.peakDiff) throw new Error(`--peak-diff expects <sha>:<path>, got: ${raw}`);
    } else throw new Error(`unknown argument: ${a}`);
  }
  return opts;
}
