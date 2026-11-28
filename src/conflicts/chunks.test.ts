import { expect, test } from "vitest";
import { applyChoice, blockAt, hasLeftoverMarkers, parseBlocks } from "./chunks";

const TWO = [
  "head\n",
  "<<<<<<< HEAD\n",
  "ours one\n",
  "=======\n",
  "theirs one\n",
  ">>>>>>> feature\n",
  "middle\n",
  "<<<<<<< HEAD\n",
  "ours two\n",
  "ours two b\n",
  "=======\n",
  "theirs two\n",
  ">>>>>>> feature\n",
  "tail\n",
].join("");

test("two_blocks_parsed_in_order", () => {
  const blocks = parseBlocks(TWO);
  expect(blocks).toHaveLength(2);
  expect(blocks[0]).toMatchObject({ ours: "ours one\n", theirs: "theirs one\n", base: null, malformed: false });
  expect(blocks[1]).toMatchObject({
    ours: "ours two\nours two b\n",
    theirs: "theirs two\n",
    base: null,
    malformed: false,
  });
  expect(TWO.slice(blocks[0].from, blocks[0].to)).toBe(
    "<<<<<<< HEAD\nours one\n=======\ntheirs one\n>>>>>>> feature\n",
  );
  expect(blocks[0].to).toBeLessThan(blocks[1].from);
  expect(TWO.slice(blocks[1].to)).toBe("tail\n");
});

test("diff3_base_section", () => {
  const text = "<<<<<<< HEAD\nours\n||||||| base\nbase line\n=======\ntheirs\n>>>>>>> other\n";
  const [block] = parseBlocks(text);
  expect(block).toMatchObject({ ours: "ours\n", base: "base line\n", theirs: "theirs\n", malformed: false });
  expect(block.from).toBe(0);
  expect(block.to).toBe(text.length);
});

test("choices", () => {
  const blocks = parseBlocks(TWO);
  const second = TWO.slice(blocks[1].from, blocks[1].to);
  const expected = {
    ours: "ours one\n",
    theirs: "theirs one\n",
    both: "ours one\ntheirs one\n",
  } as const;
  for (const choice of ["ours", "theirs", "both"] as const) {
    const out = applyChoice(TWO, blocks[0], choice);
    expect(out).toBe(`head\n${expected[choice]}middle\n${second}tail\n`);
    const after = parseBlocks(out);
    expect(after).toHaveLength(1);
    expect(after[0]).toMatchObject({ ours: "ours two\nours two b\n", theirs: "theirs two\n" });
  }
});

test("crlf_markers", () => {
  const text = "a\r\n<<<<<<< HEAD\r\nmine\r\n=======\r\nyours\r\n>>>>>>> b\r\nz\r\n";
  const [block] = parseBlocks(text);
  expect(block).toMatchObject({ ours: "mine\r\n", theirs: "yours\r\n", base: null, malformed: false });
  expect(applyChoice(text, block, "both")).toBe("a\r\nmine\r\nyours\r\nz\r\n");
  expect(applyChoice(text, block, "theirs")).toBe("a\r\nyours\r\nz\r\n");
});

test("malformed_block", () => {
  const text = "x\n<<<<<<< HEAD\nours\n=======\ntheirs\n";
  const blocks = parseBlocks(text);
  expect(blocks).toHaveLength(1);
  expect(blocks[0].malformed).toBe(true);
  expect(blocks[0].to).toBe(text.length);
  expect(hasLeftoverMarkers(text)).toBe(true);
});

test("markdown_underline_not_leftover", () => {
  expect(hasLeftoverMarkers("A\n=======\n")).toBe(false);
  expect(parseBlocks("A\n=======\n")).toEqual([]);
  expect(hasLeftoverMarkers("|||||||\n")).toBe(false);
  expect(hasLeftoverMarkers("<<<<<<<<\n")).toBe(false);
  expect(hasLeftoverMarkers("x\r\n>>>>>>>\r\n")).toBe(true);
  expect(hasLeftoverMarkers("<<<<<<< HEAD")).toBe(true);
});

test("block_at_offsets", () => {
  const blocks = parseBlocks(TWO);
  expect(blockAt(blocks, blocks[1].from + 3)).toBe(1);
  expect(blockAt(blocks, blocks[0].from)).toBe(0);
  expect(blockAt(blocks, 0)).toBe(-1);
  expect(blockAt(blocks, blocks[0].to)).toBe(-1);
  expect(blockAt(blocks, TWO.length)).toBe(-1);
});

test("a second <<<<<<< inside a block ends the first as malformed", () => {
  const text = "<<<<<<< a\nx\n<<<<<<< b\ny\n=======\nz\n>>>>>>> c\n";
  const blocks = parseBlocks(text);
  expect(blocks).toHaveLength(2);
  expect(blocks[0].malformed).toBe(true);
  expect(blocks[0].to).toBe(blocks[1].from);
  expect(blocks[1].from).toBe(text.indexOf("<<<<<<< b"));
  expect(blocks[1]).toMatchObject({ ours: "y\n", theirs: "z\n", malformed: false, to: text.length });
});
