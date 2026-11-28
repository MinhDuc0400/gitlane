// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { ConflictDoc, ConflictFile } from "../types";
import type { Pane } from "./cmPane";

/** An in-memory stand-in for a CodeMirror pane; real CodeMirror is checked by hand. */
class FakePane implements Pane {
  text: string;
  pos = 0;
  destroyed = false;
  private fns: ((text: string) => void)[] = [];
  constructor(
    readonly parent: HTMLElement,
    readonly opts: { text: string; readOnly: boolean; lineSeparator: "\n" | "\r\n" },
  ) {
    this.text = opts.text;
  }
  getText() {
    return this.text;
  }
  setText(text: string) {
    this.text = text;
    this.pos = Math.min(this.pos, text.length);
    this.emit();
  }
  cursor() {
    return this.pos;
  }
  setCursor(offset: number) {
    this.pos = offset;
    this.emit();
  }
  onChange(fn: (text: string) => void) {
    this.fns.push(fn);
  }
  destroy() {
    this.destroyed = true;
  }
  /** What a user's edit in the editor would do. */
  type(text: string) {
    act(() => this.setText(text));
  }
  moveTo(offset: number) {
    act(() => this.setCursor(offset));
  }
  private emit() {
    this.fns.forEach((f) => f(this.text));
  }
}

const panes: FakePane[] = [];
vi.mock("./cmPane", () => ({
  createPane: vi.fn((parent: HTMLElement, opts: { text: string; readOnly: boolean; lineSeparator: "\n" | "\r\n" }) => {
    const p = new FakePane(parent, opts);
    panes.push(p);
    return p;
  }),
}));
vi.mock("../api", () => ({ conflictDoc: vi.fn() }));
vi.mock("../dialogs/confirm", () => ({ confirmAction: vi.fn() }));
vi.mock("../menu", () => ({ showContextMenu: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
import * as api from "../api";
import { confirmAction } from "../dialogs/confirm";
import type { OpOutcome } from "../ops/useOps";
import { ConflictView } from "./ConflictView";

beforeEach(() => {
  vi.clearAllMocks();
  panes.length = 0;
});
afterEach(cleanup);

const file: ConflictFile = { path: "src/a.txt", kind: "BothModified", text: true, submodule: false };
const block = (ours: string, theirs: string, nl = "\n") =>
  `<<<<<<< HEAD${nl}${ours}${nl}=======${nl}${theirs}${nl}>>>>>>> topic${nl}`;
const TWO = `top\n${block("o1", "t1")}mid\n${block("o2", "t2")}end\n`;

const ok: OpOutcome = { ok: true, result: { message: null, restore: null } } as unknown as OpOutcome;

async function open(output: string, over: Partial<ConflictDoc> = {}) {
  vi.mocked(api.conflictDoc).mockResolvedValue({ file, ours: "ours text\n", theirs: "theirs text\n", output, ...over });
  const run = vi.fn(async () => ok);
  const onClose = vi.fn();
  render(<ConflictView root="/r" file={file} run={run} onClose={onClose} />);
  await screen.findByRole("button", { name: "Mark resolved" });
  return { run, onClose };
}
const outputPane = () => panes.find((p) => !p.opts.readOnly)!;
const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;

test("opens_with_working_file_text", async () => {
  await open(TWO);
  expect(api.conflictDoc).toHaveBeenCalledWith("/r", "src/a.txt");
  expect(panes).toHaveLength(3);
  expect(outputPane().getText()).toBe(TWO);
  expect(panes.filter((p) => p.opts.readOnly).map((p) => p.opts.text)).toEqual(["ours text\n", "theirs text\n"]);
  expect(screen.getByText("src/a.txt")).toBeTruthy();
  expect(screen.getByText("Both modified")).toBeTruthy();
});

test("take_theirs_replaces_block_at_cursor", async () => {
  await open(TWO);
  outputPane().moveTo(TWO.indexOf("o1"));
  fireEvent.click(button("Take theirs"));
  expect(outputPane().getText()).toBe(`top\nt1\nmid\n${block("o2", "t2")}end\n`);
});

test("take ours and take both act on the block at the cursor", async () => {
  await open(TWO);
  outputPane().moveTo(TWO.indexOf("o2"));
  fireEvent.click(button("Take both"));
  expect(outputPane().getText()).toBe(`top\n${block("o1", "t1")}mid\no2\nt2\nend\n`);
  outputPane().moveTo(4);
  fireEvent.click(button("Take ours"));
  expect(outputPane().getText()).toBe(`top\no1\nmid\no2\nt2\nend\n`);
});

test("take buttons are disabled outside a block and in a malformed block", async () => {
  const malformed = `a\n<<<<<<< HEAD\nours only\n`;
  await open(`x\n${block("o", "t")}${malformed}`);
  outputPane().moveTo(0);
  for (const n of ["Take ours", "Take theirs", "Take both"]) expect(button(n).disabled).toBe(true);
  outputPane().moveTo(3);
  for (const n of ["Take ours", "Take theirs", "Take both"]) expect(button(n).disabled).toBe(false);
  outputPane().moveTo(outputPane().getText().indexOf("ours only"));
  for (const n of ["Take ours", "Take theirs", "Take both"]) expect(button(n).disabled).toBe(true);
});

test("mark_resolved_disabled_with_markers", async () => {
  await open(TWO);
  expect(button("Mark resolved").disabled).toBe(true);
});

test("mark_resolved_sends_resolve_file", async () => {
  const { run, onClose } = await open(TWO);
  outputPane().type("all resolved\n");
  expect(button("Mark resolved").disabled).toBe(false);
  await act(async () => fireEvent.click(button("Mark resolved")));
  expect(run).toHaveBeenCalledWith({ kind: "ResolveFile", path: "src/a.txt", content: "all resolved\n" }, { stream: false });
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("a failed Mark resolved keeps the view open", async () => {
  const { run, onClose } = await open("done\n");
  run.mockResolvedValueOnce({ ok: false, error: "boom", cancelled: false });
  await act(async () => fireEvent.click(button("Mark resolved")));
  expect(run).toHaveBeenCalledTimes(1);
  expect(onClose).not.toHaveBeenCalled();
});

test("crlf_file_keeps_crlf_on_save", async () => {
  const crlf = `a\r\n${block("o", "t", "\r\n")}b\r\n`;
  const { run } = await open(crlf);
  expect(outputPane().opts.lineSeparator).toBe("\r\n");
  outputPane().moveTo(crlf.indexOf("o\r\n"));
  fireEvent.click(button("Take theirs"));
  expect(outputPane().getText()).toBe("a\r\nt\r\nb\r\n");
  await act(async () => fireEvent.click(button("Mark resolved")));
  expect(run).toHaveBeenCalledWith({ kind: "ResolveFile", path: "src/a.txt", content: "a\r\nt\r\nb\r\n" }, { stream: false });
});

test("an LF file uses the LF separator", async () => {
  await open(TWO);
  expect(outputPane().opts.lineSeparator).toBe("\n");
});

test("previous_next_move_cursor", async () => {
  await open(TWO);
  const first = TWO.indexOf("<<<<<<<");
  const second = TWO.indexOf("<<<<<<<", first + 1);
  expect(button("Previous conflict").disabled).toBe(true);
  fireEvent.click(button("Next conflict"));
  expect(outputPane().cursor()).toBe(first);
  fireEvent.click(button("Next conflict"));
  expect(outputPane().cursor()).toBe(second);
  expect(button("Next conflict").disabled).toBe(true);
  fireEvent.click(button("Previous conflict"));
  expect(outputPane().cursor()).toBe(first);
  expect(button("Previous conflict").disabled).toBe(true);
});

test("stray markers that are not a complete conflict show the fix-by-hand message", async () => {
  await open("a\n>>>>>>> topic\nb\n");
  expect(screen.getByText("Conflict markers remain that aren't a complete conflict. Fix them by hand, then Mark resolved.")).toBeTruthy();
  expect(button("Mark resolved").disabled).toBe(true);
});

test("no fix-by-hand message while a complete conflict remains", async () => {
  await open(TWO);
  expect(screen.queryByText(/Fix them by hand/)).toBeNull();
});

test("a load failure shows the error verbatim", async () => {
  vi.mocked(api.conflictDoc).mockRejectedValue("src/a.txt is not in conflict.");
  render(<ConflictView root="/r" file={file} run={vi.fn()} onClose={vi.fn()} />);
  expect((await screen.findByRole("alert")).textContent).toBe("src/a.txt is not in conflict.");
  expect(panes).toHaveLength(0);
});

test("close_button_calls_onClose", async () => {
  const { onClose } = await open(TWO);
  fireEvent.click(screen.getByRole("button", { name: "Close conflict" }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("unmounting destroys the panes", async () => {
  await open(TWO);
  cleanup();
  expect(panes.every((p) => p.destroyed)).toBe(true);
});

const binary: ConflictFile = { path: "img/logo.png", kind: "ModifiedByUsDeletedByThem", text: false, submodule: false };

test("a binary conflict shows the pick-a-side panel and no editor", () => {
  render(<ConflictView root="/r" file={binary} run={vi.fn()} onClose={vi.fn()} />);
  expect(screen.getByText("Modified by us, deleted by them")).toBeTruthy();
  expect(screen.getByText("Ours modified it; theirs deleted it.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Keep ours" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Delete" })).toBeTruthy();
  expect(panes).toHaveLength(0);
  expect(api.conflictDoc).not.toHaveBeenCalled();
});

test("a keep button runs TakeSide without confirming and closes", async () => {
  const run = vi.fn(async () => ok);
  const onClose = vi.fn();
  render(<ConflictView root="/r" file={binary} run={run} onClose={onClose} />);
  await act(async () => fireEvent.click(button("Keep ours")));
  expect(confirmAction).not.toHaveBeenCalled();
  expect(run).toHaveBeenCalledWith({ kind: "TakeSide", path: "img/logo.png", side: "Ours" }, { stream: false });
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("a deleting button confirms first and runs only when confirmed", async () => {
  const run = vi.fn(async () => ok);
  const onClose = vi.fn();
  vi.mocked(confirmAction).mockResolvedValueOnce(false);
  render(<ConflictView root="/r" file={binary} run={run} onClose={onClose} />);
  await act(async () => fireEvent.click(button("Delete")));
  expect(confirmAction).toHaveBeenCalledWith("Delete img/logo.png? The file is removed from the working copy and the index.", "Delete");
  expect(run).not.toHaveBeenCalled();
  vi.mocked(confirmAction).mockResolvedValueOnce(true);
  await act(async () => fireEvent.click(button("Delete")));
  expect(run).toHaveBeenCalledWith({ kind: "TakeSide", path: "img/logo.png", side: "Theirs" }, { stream: false });
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("a failed side pick keeps the view open", async () => {
  const run = vi.fn(async () => ({ ok: false, error: "boom", cancelled: false }) as OpOutcome);
  const onClose = vi.fn();
  render(<ConflictView root="/r" file={binary} run={run} onClose={onClose} />);
  await act(async () => fireEvent.click(button("Keep ours")));
  expect(onClose).not.toHaveBeenCalled();
});

test("BothModified that is not text gets the panel", () => {
  render(<ConflictView root="/r" file={{ path: "b.bin", kind: "BothModified", text: false, submodule: false }} run={vi.fn()} onClose={vi.fn()} />);
  expect(screen.getByRole("button", { name: "Keep theirs" })).toBeTruthy();
  expect(panes).toHaveLength(0);
});

test("a failed or declined side pick re-enables the buttons", async () => {
  const run = vi.fn(async () => ({ ok: false, error: "boom", cancelled: false }) as OpOutcome);
  render(<ConflictView root="/r" file={binary} run={run} onClose={vi.fn()} />);
  await act(async () => fireEvent.click(button("Keep ours")));
  expect(button("Keep ours").disabled).toBe(false);
  expect(button("Delete").disabled).toBe(false);
  vi.mocked(confirmAction).mockResolvedValueOnce(false);
  await act(async () => fireEvent.click(button("Delete")));
  expect(button("Keep ours").disabled).toBe(false);
  expect(button("Delete").disabled).toBe(false);
});

test("a double click on Delete opens one confirmation", async () => {
  let answer!: (v: boolean) => void;
  vi.mocked(confirmAction).mockReturnValueOnce(new Promise<boolean>((r) => (answer = r)));
  const run = vi.fn(async () => ok);
  render(<ConflictView root="/r" file={binary} run={run} onClose={vi.fn()} />);
  fireEvent.click(button("Delete"));
  fireEvent.click(button("Delete"));
  expect(confirmAction).toHaveBeenCalledTimes(1);
  expect(button("Keep ours").disabled).toBe(true);
  await act(async () => answer(true));
  expect(run).toHaveBeenCalledTimes(1);
});
