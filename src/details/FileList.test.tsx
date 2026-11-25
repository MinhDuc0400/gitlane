// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { FileChange } from "../types";
import { FileList } from "./FileList";

const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
beforeEach(() => {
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

const file = (i: number, over: Partial<FileChange> = {}): FileChange => ({
  path: `dir/file${i}.txt`,
  old_path: null,
  status: "Modified",
  additions: i,
  deletions: 1,
  binary: false,
  ...over,
});

test("file_list_with_10000_files_renders_few_rows", () => {
  const files = Array.from({ length: 10000 }, (_, i) => file(i));
  const { container } = render(<FileList files={files} onOpen={vi.fn()} onContext={vi.fn()} />);
  const rows = container.querySelectorAll(".file-row");
  expect(rows.length).toBeGreaterThan(0);
  expect(rows.length).toBeLessThan(200);
});

test("shows status, rename arrow, counts and binary; click and right-click report the file", () => {
  const files = [
    file(1, { status: "Renamed", old_path: "old/a.txt", path: "new/a.txt" }),
    file(2, { status: "Added", binary: true }),
  ];
  const onOpen = vi.fn();
  const onContext = vi.fn();
  render(<FileList files={files} onOpen={onOpen} onContext={onContext} />);
  expect(screen.getByText("old/a.txt → new/a.txt")).toBeInTheDocument();
  expect(screen.getByText("R")).toBeInTheDocument();
  expect(screen.getByText("A")).toBeInTheDocument();
  expect(screen.getByText("binary")).toBeInTheDocument();
  expect(screen.getByText("+1 −1")).toBeInTheDocument();
  fireEvent.click(screen.getByText("old/a.txt → new/a.txt"));
  expect(onOpen).toHaveBeenCalledWith(files[0]);
  fireEvent.contextMenu(screen.getByText("dir/file2.txt"));
  expect(onContext).toHaveBeenCalledWith(files[1]);
});
