// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Blame, BlameChunk } from "../types";

vi.mock("../api", () => ({ fileBlame: vi.fn() }));

import * as api from "../api";
import { BlameView } from "./BlameView";
import { maxDisplayColumns } from "./blameLayout";

const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
beforeEach(() => {
  vi.resetAllMocks();
  // jsdom has no layout: give the scroll container a viewport of 400 px (20 rows).
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get() {
      return (this as HTMLElement).classList.contains("bl-scroll") ? 400 : 0;
    },
  });
});
afterEach(() => {
  cleanup();
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
});

const A = "a".repeat(40);
const B = "b".repeat(40);
const ZERO = "0".repeat(40);
const chunk = (sha: string, start: number, count: number, over: Partial<BlameChunk> = {}): BlameChunk => ({
  sha,
  start,
  count,
  author: sha === A ? "Ada" : sha === B ? "Bob" : "Not Committed Yet",
  time: 1_700_000_000,
  summary: sha === A ? "add parser" : sha === B ? "fix parser" : "Version of a.ts from a.ts",
  path: "a.ts",
  boundary: false,
  uncommitted: sha === ZERO,
  ...over,
});
const blame = (chunks: BlameChunk[], lines: string[], over: Partial<Blame> = {}): Blame => ({
  chunks,
  lines,
  too_large: false,
  binary: false,
  ...over,
});

function setup(b: Blame | Promise<Blame>, rev: string | null = null) {
  vi.mocked(api.fileBlame).mockReturnValue(Promise.resolve(b));
  const onShowCommit = vi.fn();
  const view = render(<BlameView root="/r" path="a.ts" rev={rev} onShowCommit={onShowCommit} />);
  return { onShowCommit, ...view };
}

const rows = (c: HTMLElement) => [...c.querySelectorAll<HTMLElement>(".bl-row")];

test("asks for the blame of the file at the revision", async () => {
  setup(blame([chunk(A, 1, 1)], ["x"]), B);
  await screen.findByText("x");
  expect(api.fileBlame).toHaveBeenCalledWith("/r", "a.ts", B);
});

test("shows a message while loading", () => {
  vi.mocked(api.fileBlame).mockReturnValue(new Promise(() => {}));
  render(<BlameView root="/r" path="a.ts" rev={null} onShowCommit={vi.fn()} />);
  expect(screen.getByText("Loading…")).toBeInTheDocument();
});

test("only the first row of a chunk carries the author, date and sha; later rows have the bar only", async () => {
  const { container } = setup(blame([chunk(A, 1, 3), chunk(B, 4, 1)], ["l1", "l2", "l3", "l4"]));
  await screen.findByText("l1");
  const r = rows(container);
  expect(r).toHaveLength(4);
  expect(within(r[0]).getByText("Ada")).toBeInTheDocument();
  expect(within(r[0]).getByRole("button", { name: "aaaaaaa" })).toBeInTheDocument();
  expect(within(r[0]).getByText("2023-11-1", { exact: false })).toBeInTheDocument();
  for (const i of [1, 2]) {
    expect(within(r[i]).queryByText("Ada")).toBeNull();
    expect(within(r[i]).queryByRole("button")).toBeNull();
    expect(r[i].querySelector(".bl-bar")).not.toBeNull();
  }
  expect(within(r[3]).getByText("Bob")).toBeInTheDocument();
  expect(screen.getAllByText("Ada")).toHaveLength(1);
});

test("rows of one commit share the bar colour and other commits differ", async () => {
  const { container } = setup(blame([chunk(A, 1, 2), chunk(B, 3, 1)], ["1", "2", "3"]));
  await screen.findByText("1");
  const bar = (i: number) => rows(container)[i].querySelector<HTMLElement>(".bl-bar")!.style.background;
  expect(bar(0)).toBe(bar(1));
  expect(bar(0)).not.toBe(bar(2));
  expect(bar(0)).not.toBe("");
});

test("hovering the gutter shows the summary and the full date", async () => {
  const { container } = setup(blame([chunk(A, 1, 2)], ["1", "2"]));
  await screen.findByText("1");
  for (const row of rows(container)) {
    const title = row.querySelector<HTMLElement>(".bl-gutter")!.title;
    expect(title).toContain("add parser");
    expect(title).toContain("Ada");
    expect(title).toMatch(/\d{4}-\d{2}-\d{2} \d{2}:\d{2}/);
    expect(title).toContain(A);
  }
});

test("clicking the sha selects the commit with its full id", async () => {
  const { onShowCommit } = setup(blame([chunk(A, 1, 1)], ["x"]));
  fireEvent.click(await screen.findByRole("button", { name: "aaaaaaa" }));
  expect(onShowCommit).toHaveBeenCalledWith(A);
});

test("the sha is a real button, so Tab reaches it and Enter activates it", async () => {
  setup(blame([chunk(A, 1, 1)], ["x"]));
  const btn = await screen.findByRole("button", { name: "aaaaaaa" });
  expect(btn.tagName).toBe("BUTTON");
  expect(btn).not.toHaveAttribute("tabindex", "-1");
});

test("uncommitted lines say so, ignore git's summary and are not clickable", async () => {
  const { container, onShowCommit } = setup(blame([chunk(ZERO, 1, 1), chunk(A, 2, 1)], ["new", "old"]));
  await screen.findByText("new");
  const first = rows(container)[0];
  expect(within(first).getByText("Uncommitted")).toBeInTheDocument();
  expect(within(first).queryByRole("button")).toBeNull();
  expect(screen.queryByText("Not Committed Yet")).toBeNull();
  expect(first.querySelector<HTMLElement>(".bl-gutter")!.title).not.toContain("Version of");
  fireEvent.click(within(first).getByText("Uncommitted"));
  expect(onShowCommit).not.toHaveBeenCalled();
});

test("a trailing CR is not part of the displayed line", async () => {
  const { container } = setup(blame([chunk(A, 1, 2)], ["one\r", "two"]));
  await screen.findByText("two");
  const code = [...container.querySelectorAll(".bl-code")].map((e) => e.textContent);
  expect(code).toEqual(["one", "two"]);
});

test("long files render only the visible window of rows", async () => {
  const lines = Array.from({ length: 10_000 }, (_, i) => `line ${i}`);
  const { container } = setup(blame([chunk(A, 1, 5_000), chunk(B, 5_001, 5_000)], lines));
  await screen.findByText("line 0");
  const n = rows(container).length;
  expect(n).toBeGreaterThan(15);
  expect(n).toBeLessThan(100);
  expect(container.querySelector<HTMLElement>(".bl-spacer")!.style.height).toBe(`${10_000 * 20}px`);
  expect(screen.queryByText("line 9999")).toBeNull();
});

test("rows are 20 px tall and long lines do not wrap", async () => {
  const { container } = setup(blame([chunk(A, 1, 2)], ["a".repeat(500), "b"]));
  await screen.findByText("b");
  const r = rows(container);
  expect(r[0].style.top).toBe("0px");
  expect(r[1].style.top).toBe("20px");
  expect(r[0].style.height).toBe("20px");
});

test("a binary file has its own message", async () => {
  setup(blame([], [], { binary: true }));
  expect(await screen.findByText("This file is binary, so blame is not shown.")).toBeInTheDocument();
});

test("a file over the cap has its own message", async () => {
  setup(blame([], [], { too_large: true }));
  expect(await screen.findByText("This file is larger than 5 MiB or 50,000 lines, so blame is not shown.")).toBeInTheDocument();
});

test("an empty file has its own message", async () => {
  setup(blame([], []));
  expect(await screen.findByText("This file is empty.")).toBeInTheDocument();
});

test("an error is shown as an alert", async () => {
  vi.mocked(api.fileBlame).mockRejectedValue("fatal: bad object");
  render(<BlameView root="/r" path="a.ts" rev={null} onShowCommit={vi.fn()} />);
  expect(await screen.findByRole("alert")).toHaveTextContent("fatal: bad object");
});

test("the table is as wide as its longest line, whichever rows are rendered", async () => {
  const lines = Array.from({ length: 1_000 }, (_, i) => `line ${i}`);
  lines[5] = "x".repeat(300) + "\r";
  const { container } = setup(blame([chunk(A, 1, 1_000)], lines));
  await screen.findByText("line 0");
  const spacer = container.querySelector<HTMLElement>(".bl-spacer")!;
  expect(spacer.style.getPropertyValue("--bl-cols")).toBe(String(maxDisplayColumns(lines)));
  expect(spacer.style.getPropertyValue("--bl-cols")).toBe("301");
  // Scroll far below the long line: it is no longer rendered, the width must not change.
  const scroll = container.querySelector<HTMLElement>(".bl-scroll")!;
  scroll.scrollTop = 600 * 20;
  fireEvent.scroll(scroll);
  await screen.findByText("line 600");
  expect(screen.queryByText("x".repeat(300))).toBeNull();
  expect(container.querySelector<HTMLElement>(".bl-spacer")!.style.getPropertyValue("--bl-cols")).toBe("301");
});
