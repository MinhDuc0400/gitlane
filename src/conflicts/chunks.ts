// Conflict-marker blocks in a working-tree file. Pure text handling: offsets and
// section strings keep the file's own line breaks, so untouched text stays byte-identical.

export type Choice = "ours" | "theirs" | "both";

export interface Block {
  /** Character offset of the block's `<<<<<<<` line start. */
  from: number;
  /** Offset just past the block's `>>>>>>>` line, including its line break if any. */
  to: number;
  /** Lines between `<<<<<<<` and `|||||||`/`=======`, with their original line breaks. */
  ours: string;
  /** The `|||||||` section, or null when the file is merge-style. */
  base: string | null;
  theirs: string;
  /** True when the block has no matching `=======` or `>>>>>>>`. */
  malformed: boolean;
}

interface Line {
  /** Offset of the line's first character. */
  start: number;
  /** The line including its line break. */
  raw: string;
  /** The line without `\n` and without a single trailing `\r`. */
  text: string;
}

function splitLines(text: string): Line[] {
  const lines: Line[] = [];
  let start = 0;
  while (start < text.length) {
    const nl = text.indexOf("\n", start);
    const end = nl === -1 ? text.length : nl + 1;
    const raw = text.slice(start, end);
    let body = nl === -1 ? raw : raw.slice(0, -1);
    if (body.endsWith("\r")) body = body.slice(0, -1);
    lines.push({ start, raw, text: body });
    start = end;
  }
  return lines;
}

/** `marker` followed by end of line or a space. */
function isMarker(line: string, marker: string): boolean {
  if (!line.startsWith(marker)) return false;
  const rest = line.slice(marker.length);
  return rest === "" || rest.startsWith(" ");
}

const OPEN = "<<<<<<<";
const BASE = "|||||||";
const SEP = "=======";
const CLOSE = ">>>>>>>";

/** The conflict blocks in `text`, in order. */
export function parseBlocks(text: string): Block[] {
  const blocks: Block[] = [];
  let current: { from: number; section: "ours" | "base" | "theirs"; ours: string; base: string | null; theirs: string } | null =
    null;

  const finish = (to: number, malformed: boolean) => {
    if (!current) return;
    const { from, ours, base, theirs } = current;
    blocks.push({ from, to, ours, base, theirs, malformed });
    current = null;
  };

  for (const line of splitLines(text)) {
    if (isMarker(line.text, OPEN)) {
      // A new block before the open one closed leaves the open one malformed.
      finish(line.start, true);
      current = { from: line.start, section: "ours", ours: "", base: null, theirs: "" };
      continue;
    }
    if (!current) continue;
    if (current.section === "ours" && isMarker(line.text, BASE)) {
      current.section = "base";
      current.base = "";
    } else if (current.section !== "theirs" && line.text === SEP) {
      current.section = "theirs";
    } else if (current.section === "theirs" && isMarker(line.text, CLOSE)) {
      finish(line.start + line.raw.length, false);
    } else if (current.section === "base") {
      current.base += line.raw;
    } else {
      current[current.section] += line.raw;
    }
  }
  finish(text.length, true);
  return blocks;
}

/** `text` with `block` replaced by the chosen side (`both` is ours then theirs). */
export function applyChoice(text: string, block: Block, choice: Choice): string {
  const replacement = choice === "ours" ? block.ours : choice === "theirs" ? block.theirs : block.ours + block.theirs;
  return text.slice(0, block.from) + replacement + text.slice(block.to);
}

/** Index of the block containing `offset`, or -1. */
export function blockAt(blocks: Block[], offset: number): number {
  return blocks.findIndex((b) => offset >= b.from && offset < b.to);
}

/** Same rule as `has_leftover_markers` in `crates/gitlane-core/src/conflicts.rs`. */
export function hasLeftoverMarkers(text: string): boolean {
  return text.split("\n").some((raw) => {
    const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
    return isMarker(line, OPEN) || isMarker(line, CLOSE);
  });
}
