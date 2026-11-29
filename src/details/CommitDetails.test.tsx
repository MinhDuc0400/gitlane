// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { CommitDetails as Details, FileChange } from "../types";

vi.mock("../api", () => ({
  commitDetails: vi.fn(),
  commitFiles: vi.fn(),
  openInEditor: vi.fn(),
  revealInFinder: vi.fn(),
}));
vi.mock("../menu", () => ({ showContextMenu: vi.fn() }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText: vi.fn() }));

import * as api from "../api";
import { setPlatformForTest } from "../keys/platform";
import { showContextMenu } from "../menu";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { CommitDetails } from "./CommitDetails";

const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
beforeEach(() => {
  vi.resetAllMocks();
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get() {
      return (this as HTMLElement).classList.contains("file-scroll") ? 440 : 0;
    },
  });
});
afterEach(() => {
  cleanup();
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
});

const SHA = "a".repeat(40);
const P1 = "1".repeat(40);
const P2 = "2".repeat(40);
const person = (name: string, time = 1_700_000_000) => ({ name, email: `${name.toLowerCase()}@x.dev`, time });
const details = (parents: string[], over: Partial<Details> = {}): Details => ({
  sha: SHA,
  parents,
  author: person("Ada"),
  committer: person("Ada"),
  message: "Fix the thing\n\nLonger body\nsecond line\n",
  ...over,
});
const files: FileChange[] = [
  { path: "src/a.ts", old_path: null, status: "Modified", additions: 3, deletions: 1, binary: false },
];

test("renders summary, body, author and the file list; clicking a file opens it", async () => {
  vi.mocked(api.commitDetails).mockResolvedValue(details([P1]));
  vi.mocked(api.commitFiles).mockResolvedValue(files);
  const onOpenFile = vi.fn();
  render(<CommitDetails root="/r" sha={SHA} onOpenFile={onOpenFile} onJump={vi.fn()} onError={vi.fn()} />);
  expect(await screen.findByText("Fix the thing")).toBeInTheDocument();
  expect(screen.getByText(/Longer body/)).toBeInTheDocument();
  expect(screen.getByText(/Ada/)).toBeInTheDocument();
  expect(screen.getByText(/ada@x\.dev/)).toBeInTheDocument();
  expect(screen.queryByText(/Changes vs/)).toBeNull();
  fireEvent.click(await screen.findByText("src/a.ts"));
  expect(onOpenFile).toHaveBeenCalledWith(files[0], null);
  expect(api.commitFiles).toHaveBeenCalledWith("/r", SHA, null);
});

test("parent links jump; the sha copy button copies the full sha", async () => {
  vi.mocked(api.commitDetails).mockResolvedValue(details([P1]));
  vi.mocked(api.commitFiles).mockResolvedValue([]);
  vi.mocked(writeText).mockResolvedValue(undefined);
  const onJump = vi.fn();
  render(<CommitDetails root="/r" sha={SHA} onOpenFile={vi.fn()} onJump={onJump} onError={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "1111111" }));
  expect(onJump).toHaveBeenCalledWith(P1);
  fireEvent.click(screen.getByRole("button", { name: "Copy SHA" }));
  expect(writeText).toHaveBeenCalledWith(SHA);
});

test("a merge shows a parent picker; choosing parent 2 reloads the files vs parent 2", async () => {
  vi.mocked(api.commitDetails).mockResolvedValue(details([P1, P2], { committer: person("Bob") }));
  vi.mocked(api.commitFiles).mockResolvedValue(files);
  const onOpenFile = vi.fn();
  render(<CommitDetails root="/r" sha={SHA} onOpenFile={onOpenFile} onJump={vi.fn()} onError={vi.fn()} />);
  expect(await screen.findByText(/Changes vs/)).toBeInTheDocument();
  expect(screen.getByText(/Committer/)).toBeInTheDocument();
  expect(api.commitFiles).toHaveBeenLastCalledWith("/r", SHA, 1);
  fireEvent.click(screen.getByRole("button", { name: "parent 2 2222222" }));
  await waitFor(() => expect(api.commitFiles).toHaveBeenLastCalledWith("/r", SHA, 2));
  fireEvent.click(await screen.findByText("src/a.ts"));
  expect(onOpenFile).toHaveBeenCalledWith(files[0], 2);
});

test("on Windows the file menu joins with backslashes and says Show in Explorer", async () => {
  setPlatformForTest("other");
  vi.mocked(api.commitDetails).mockResolvedValue(details([P1]));
  vi.mocked(api.commitFiles).mockResolvedValue(files);
  vi.mocked(showContextMenu).mockResolvedValue(undefined);
  vi.mocked(api.openInEditor).mockResolvedValue(undefined);
  vi.mocked(api.revealInFinder).mockResolvedValue(undefined);
  vi.mocked(writeText).mockResolvedValue(undefined);
  render(<CommitDetails root={String.raw`C:\r`} sha={SHA} onOpenFile={vi.fn()} onJump={vi.fn()} onError={vi.fn()} />);
  fireEvent.contextMenu(await screen.findByText("src/a.ts"));
  await waitFor(() => expect(showContextMenu).toHaveBeenCalled());
  const items = vi.mocked(showContextMenu).mock.calls[0][0];
  expect(items.map((i) => i.label)).toEqual(["Open in editor", "Show in Explorer", "Copy path"]);
  const abs = String.raw`C:\r\src\a.ts`;
  items[0].action!();
  expect(api.openInEditor).toHaveBeenCalledWith(abs);
  items[1].action!();
  expect(api.revealInFinder).toHaveBeenCalledWith(abs);
  items[2].action!();
  expect(writeText).toHaveBeenCalledWith(abs);
});

test("file context menu offers open, reveal and copy path", async () => {
  vi.mocked(api.commitDetails).mockResolvedValue(details([P1]));
  vi.mocked(api.commitFiles).mockResolvedValue(files);
  vi.mocked(showContextMenu).mockResolvedValue(undefined);
  vi.mocked(api.openInEditor).mockResolvedValue(undefined);
  vi.mocked(api.revealInFinder).mockRejectedValue("File not found: /r/src/a.ts");
  vi.mocked(writeText).mockResolvedValue(undefined);
  const onError = vi.fn();
  render(<CommitDetails root="/r" sha={SHA} onOpenFile={vi.fn()} onJump={vi.fn()} onError={onError} />);
  fireEvent.contextMenu(await screen.findByText("src/a.ts"));
  await waitFor(() => expect(showContextMenu).toHaveBeenCalled());
  const items = vi.mocked(showContextMenu).mock.calls[0][0];
  expect(items.map((i) => i.label)).toEqual(["Open in editor", "Reveal in Finder", "Copy path"]);
  items[0].action!();
  expect(api.openInEditor).toHaveBeenCalledWith("/r/src/a.ts");
  items[1].action!();
  await waitFor(() => expect(onError).toHaveBeenCalledWith("File not found: /r/src/a.ts"));
  items[2].action!();
  expect(writeText).toHaveBeenCalledWith("/r/src/a.ts");
});

test("with onFileView the file menu also offers File history and Blame at this commit", async () => {
  vi.mocked(api.commitDetails).mockResolvedValue(details([P1]));
  vi.mocked(api.commitFiles).mockResolvedValue(files);
  vi.mocked(showContextMenu).mockResolvedValue(undefined);
  const onFileView = vi.fn();
  render(<CommitDetails root="/r" sha={SHA} onOpenFile={vi.fn()} onFileView={onFileView} onJump={vi.fn()} onError={vi.fn()} />);
  fireEvent.contextMenu(await screen.findByText("src/a.ts"));
  await waitFor(() => expect(showContextMenu).toHaveBeenCalled());
  const items = vi.mocked(showContextMenu).mock.calls[0][0];
  expect(items.map((i) => i.label)).toEqual(["Open in editor", "Reveal in Finder", "Copy path", "File history", "Blame"]);
  items[3].action!();
  expect(onFileView).toHaveBeenLastCalledWith({ path: "src/a.ts", rev: SHA, mode: "history" });
  items[4].action!();
  expect(onFileView).toHaveBeenLastCalledWith({ path: "src/a.ts", rev: SHA, mode: "blame" });
});
