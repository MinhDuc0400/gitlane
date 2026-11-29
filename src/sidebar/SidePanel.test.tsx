// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { GraphFilter, SidePanelData } from "../types";
import { SidePanel } from "./SidePanel";

beforeEach(() => {
  try {
    localStorage.clear();
  } catch {
    // no storage in this environment
  }
});
afterEach(cleanup);

const data: SidePanelData = {
  local: [
    { name: "main", full: "refs/heads/main", sha: "a1", upstream: "origin/main", ahead: 2, behind: 0, gone: false, is_head: true },
    { name: "feature/x", full: "refs/heads/feature/x", sha: "b2", upstream: "origin/feature/x", ahead: 0, behind: 3, gone: false, is_head: false },
    { name: "old", full: "refs/heads/old", sha: "c3", upstream: "origin/old", ahead: 0, behind: 0, gone: true, is_head: false },
  ],
  remote: [
    { name: "origin/main", full: "refs/remotes/origin/main", remote: "origin", sha: "a1" },
    { name: "origin/feature/x", full: "refs/remotes/origin/feature/x", remote: "origin", sha: "b2" },
    { name: "origin/other", full: "refs/remotes/origin/other", remote: "origin", sha: "d4" },
  ],
  tags: [{ name: "v1", full: "refs/tags/v1", sha: "e5" }],
  stashes: [{ index: 0, name: "stash@{0}", sha: "f6", message: "WIP on main" }],
  errors: [],
  worktrees: [
    { path: "/repo", branch: "main", sha: "a1", is_current: true, locked: false, prunable: false },
    { path: "/wt", branch: "wtb", sha: "a1", is_current: false, locked: false, prunable: false },
  ],
};
const none: GraphFilter = { solo: [], hidden: [] };

function setup(filter: GraphFilter = none, panelData: SidePanelData | null = data, panelError: string | null = null, root = "/repo") {
  const props = {
    root,
    filter,
    onJump: vi.fn(),
    onShowCommit: vi.fn(),
    onSetFilter: vi.fn(),
    onOpenRepo: vi.fn(),
    onLocalMenu: vi.fn(),
    onRemoteMenu: vi.fn(),
    onTagMenu: vi.fn(),
    onStashMenu: vi.fn(),
    onLocalOpen: vi.fn(),
    onRemoteOpen: vi.fn(),
    onBranchDrop: vi.fn(),
    onRetry: vi.fn(),
  };
  render(<SidePanel {...props} data={panelData} error={panelError} />);
  return props;
}

/** A branch's name element by full branch name; rows show only the part after the last folder. */
const ref = (full: string) =>
  [...document.querySelectorAll<HTMLElement>(".sp-name")].find((e) => e.title.split(" → ")[0] === full) ?? null;
const section = (name: RegExp) => screen.getByRole("button", { name });

test("sections show counts and rows", () => {
  setup();
  expect(section(/^Local \(3\)/)).toBeTruthy();
  expect(section(/^Remote \(3\)/)).toBeTruthy();
  expect(section(/^Tags \(1\)/)).toBeTruthy();
  expect(section(/^Stashes \(1\)/)).toBeTruthy();
  expect(section(/^Worktrees \(2\)/)).toBeTruthy();
  expect(screen.getByText("↑2")).toBeTruthy();
  expect(screen.getByText("↓3")).toBeTruthy();
  expect(screen.getByText("gone")).toBeTruthy();
});

test("typing filters rows case-insensitively and updates counts", () => {
  setup();
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "FEAT" } });
  expect(section(/^Local \(1\)/)).toBeTruthy();
  expect(section(/^Remote \(1\)/)).toBeTruthy();
  expect(section(/^Tags \(0\)/)).toBeTruthy();
  expect(ref("origin/other")).toBeNull();
  expect(screen.queryByText("old")).toBeNull();
  expect(ref("feature/x")!).toBeTruthy();
});

test("Solo and Hide toggle filter membership", () => {
  const p = setup();
  fireEvent.click(screen.getByRole("button", { name: "Solo main" }));
  expect(p.onSetFilter).toHaveBeenLastCalledWith({ solo: ["refs/heads/main"], hidden: [] });
  fireEvent.click(screen.getByRole("button", { name: "Hide v1" }));
  // The filter prop has not changed yet, but the second click builds on the first.
  expect(p.onSetFilter).toHaveBeenLastCalledWith({ solo: ["refs/heads/main"], hidden: ["refs/tags/v1"] });
});

test("two rapid clicks before the filter prop updates both take effect", () => {
  const p = setup();
  fireEvent.click(screen.getByRole("button", { name: "Solo main" }));
  fireEvent.click(screen.getByRole("button", { name: "Hide old" }));
  expect(p.onSetFilter).toHaveBeenNthCalledWith(1, { solo: ["refs/heads/main"], hidden: [] });
  expect(p.onSetFilter).toHaveBeenNthCalledWith(2, { solo: ["refs/heads/main"], hidden: ["refs/heads/old"] });
});

test("a new filter prop replaces what earlier clicks assumed", () => {
  const props = {
    root: "/repo",
    data,
    error: null,
    onRetry: vi.fn(),
    onJump: vi.fn(),
    onShowCommit: vi.fn(),
    onSetFilter: vi.fn(),
    onOpenRepo: vi.fn(),
    onLocalMenu: vi.fn(),
    onRemoteMenu: vi.fn(),
    onTagMenu: vi.fn(),
    onStashMenu: vi.fn(),
    onLocalOpen: vi.fn(),
    onRemoteOpen: vi.fn(),
  };
  const { rerender } = render(<SidePanel {...props} filter={none} />);
  fireEvent.click(screen.getByRole("button", { name: "Solo main" }));
  rerender(<SidePanel {...props} filter={{ solo: [], hidden: ["refs/tags/v1"] }} />);
  fireEvent.click(screen.getByRole("button", { name: "Solo old" }));
  expect(props.onSetFilter).toHaveBeenLastCalledWith({ solo: ["refs/heads/old"], hidden: ["refs/tags/v1"] });
});

test("an active Solo or Hide is marked and a second click removes it", () => {
  const p = setup({ solo: ["refs/heads/main"], hidden: ["refs/heads/old"] });
  const main = screen.getByRole("button", { name: "Solo main" });
  expect(main.getAttribute("aria-pressed")).toBe("true");
  expect(screen.getByText("old").closest(".sp-row")?.classList.contains("hidden-ref")).toBe(true);
  fireEvent.click(main);
  expect(p.onSetFilter).toHaveBeenLastCalledWith({ solo: [], hidden: ["refs/heads/old"] });
  // Hiding something that is soloed replaces the solo.
  fireEvent.click(screen.getByRole("button", { name: "Hide main" }));
  expect(p.onSetFilter).toHaveBeenLastCalledWith({ solo: [], hidden: ["refs/heads/old", "refs/heads/main"] });
});

test("clicking a branch, tag or stash reveals its commit", () => {
  const p = setup();
  fireEvent.click(ref("feature/x")!);
  expect(p.onJump).toHaveBeenLastCalledWith("b2");
  fireEvent.click(screen.getByText("v1"));
  expect(p.onJump).toHaveBeenLastCalledWith("e5");
  fireEvent.click(screen.getByText("stash@{0}"));
  expect(p.onShowCommit).toHaveBeenCalledWith("f6");
});

test("double-clicking a worktree opens it", () => {
  const p = setup();
  fireEvent.doubleClick(screen.getByText("/wt"));
  expect(p.onOpenRepo).toHaveBeenCalledWith("/wt");
});

test("sections collapse", () => {
  setup();
  fireEvent.click(section(/^Tags/));
  expect(screen.queryByText("v1")).toBeNull();
  expect(section(/^Tags/).getAttribute("aria-expanded")).toBe("false");
});

test("the checked-out branch is marked", () => {
  setup();
  const row = ref("main")!.closest(".sp-row") as HTMLElement;
  expect(within(row).getByLabelText("Checked out")).toBeTruthy();
});

test("double-click a remote branch opens it; right-click rows ask for their menus", () => {
  const p = setup();
  fireEvent.doubleClick(ref("origin/other")!);
  expect(p.onRemoteOpen).toHaveBeenCalledWith(data.remote[2]);
  fireEvent.doubleClick(ref("feature/x")!);
  expect(p.onLocalOpen).toHaveBeenCalledWith(data.local[1]);

  fireEvent.contextMenu(ref("feature/x")!);
  expect(p.onLocalMenu).toHaveBeenCalledWith(data.local[1]);
  fireEvent.contextMenu(ref("origin/other")!);
  expect(p.onRemoteMenu).toHaveBeenCalledWith(data.remote[2]);
  fireEvent.contextMenu(screen.getByText("v1"));
  expect(p.onTagMenu).toHaveBeenCalledWith(data.tags[0]);
  fireEvent.contextMenu(screen.getByText("stash@{0}"));
  expect(p.onStashMenu).toHaveBeenCalledWith(data.stashes[0]);
});

test("a failed load shows the error with Retry instead of Loading", () => {
  const p = setup(none, null, "git exploded");
  expect(screen.queryByText("Loading…")).toBeNull();
  expect(screen.getByRole("alert").textContent).toContain("git exploded");
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(p.onRetry).toHaveBeenCalledTimes(1);
});

test("sections that failed to load are reported next to the ones that did", () => {
  setup(none, { ...data, stashes: [], errors: ["Stashes: fatal: bad object"] });
  expect(screen.getByRole("alert").textContent).toContain("Stashes: fatal: bad object");
  expect(section(/^Local \(3\)/)).toBeTruthy();
});

test("double-clicking Solo or Hide never opens the branch", () => {
  const p = setup();
  for (const name of ["Solo feature/x", "Hide feature/x", "Solo origin/other", "Hide origin/other"]) {
    fireEvent.doubleClick(screen.getByRole("button", { name }));
  }
  expect(p.onLocalOpen).not.toHaveBeenCalled();
  expect(p.onRemoteOpen).not.toHaveBeenCalled();
});

test("after a failed filter change the next click builds on the applied filter", async () => {
  const p = setup();
  p.onSetFilter.mockResolvedValueOnce(false);
  fireEvent.click(screen.getByRole("button", { name: "Solo main" }));
  await Promise.resolve();
  await Promise.resolve();
  fireEvent.click(screen.getByRole("button", { name: "Hide old" }));
  expect(p.onSetFilter).toHaveBeenLastCalledWith({ solo: [], hidden: ["refs/heads/old"] });
});

function dragTo(from: HTMLElement, to: HTMLElement) {
  const dataTransfer = { setData: vi.fn(), getData: vi.fn(), effectAllowed: "", dropEffect: "" };
  fireEvent.dragStart(from, { dataTransfer });
  fireEvent.dragOver(to, { dataTransfer });
  fireEvent.drop(to, { dataTransfer });
  fireEvent.dragEnd(from, { dataTransfer });
}
const row = (name: string) => ref(name)!.closest(".sp-row") as HTMLElement;

test("dragging a local row onto another reports both refs", () => {
  const p = setup();
  dragTo(row("feature/x"), row("main"));
  expect(p.onBranchDrop).toHaveBeenCalledWith({ name: "feature/x", local: true }, { name: "main", local: true });
  expect(p.onJump).not.toHaveBeenCalled();
  expect(p.onLocalOpen).not.toHaveBeenCalled();
});

test("remote rows drag and accept drops", () => {
  const p = setup();
  dragTo(row("origin/other"), row("main"));
  expect(p.onBranchDrop).toHaveBeenLastCalledWith({ name: "origin/other", local: false }, { name: "main", local: true });
  dragTo(row("main"), row("origin/feature/x"));
  expect(p.onBranchDrop).toHaveBeenLastCalledWith({ name: "main", local: true }, { name: "origin/feature/x", local: false });
});

test("dropping a row on itself does nothing, and the highlight clears", () => {
  const p = setup();
  dragTo(row("main"), row("main"));
  expect(p.onBranchDrop).not.toHaveBeenCalled();
  expect(document.querySelector(".sp-drop")).toBeNull();
});

test("a drag over another row highlights it", () => {
  setup();
  const dataTransfer = { setData: vi.fn(), effectAllowed: "", dropEffect: "" };
  fireEvent.dragStart(row("feature/x"), { dataTransfer });
  fireEvent.dragOver(row("main"), { dataTransfer });
  expect(row("main").classList.contains("sp-drop")).toBe(true);
  fireEvent.dragLeave(row("main"), { dataTransfer });
  expect(row("main").classList.contains("sp-drop")).toBe(false);
});

// Local and Remote can each hold a `feature` folder; `nth` picks one in page order (0 = Local).
const folder = (name: RegExp, nth = 0) => screen.getAllByRole("button", { name })[nth];

test("folder_collapses_and_remembers", () => {
  setup();
  const f = folder(/^feature \(1\)/);
  expect(f.getAttribute("aria-expanded")).toBe("true");
  expect(ref("feature/x")).toBeTruthy();
  fireEvent.click(f);
  expect(ref("feature/x")).toBeNull();
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("false");
  // The other branches stay.
  expect(ref("main")).toBeTruthy();
  cleanup();
  setup();
  expect(ref("feature/x")).toBeNull();
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(folder(/^feature \(1\)/));
  expect(ref("feature/x")).toBeTruthy();
});

test("branch_row_keeps_solo_and_hide", () => {
  const p = setup();
  fireEvent.click(screen.getByRole("button", { name: "Solo feature/x" }));
  expect(p.onSetFilter).toHaveBeenLastCalledWith({
    solo: ["refs/heads/feature/x"],
    hidden: [],
  });
  fireEvent.click(screen.getByRole("button", { name: "Hide feature/x" }));
  expect(p.onSetFilter).toHaveBeenLastCalledWith({
    solo: [],
    hidden: ["refs/heads/feature/x"],
  });
  // Clicking the folder does not touch the filter or jump.
  fireEvent.click(folder(/^feature \(1\)/));
  expect(p.onSetFilter).toHaveBeenCalledTimes(2);
  expect(p.onJump).not.toHaveBeenCalled();
});

test("Enter and Space on a focused folder toggle it", () => {
  setup();
  const f = folder(/^feature \(1\)/);
  fireEvent.keyDown(f, { key: "Enter" });
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("false");
  fireEvent.keyDown(f, { key: " " });
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("true");
});

test("remote branches group under their remote, then by slash", () => {
  const p = setup();
  expect(folder(/^origin \(3\)/)).toBeTruthy();
  expect(folder(/^feature \(1\)/, 1)).toBeTruthy();
  expect(ref("origin/feature/x")).toBeTruthy();
  fireEvent.doubleClick(ref("origin/other")!);
  expect(p.onRemoteOpen).toHaveBeenCalledWith(data.remote[2]);
});

test("a filter shows matching branches inside collapsed folders without forgetting the state", () => {
  setup();
  fireEvent.click(folder(/^feature \(1\)/));
  fireEvent.change(screen.getByRole("searchbox"), {
    target: { value: "feature" },
  });
  expect(ref("feature/x")).toBeTruthy();
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "" } });
  expect(ref("feature/x")).toBeNull();
});

test("a folder click while the filter has text changes nothing", () => {
  setup();
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "feature" } });
  fireEvent.click(folder(/^feature \(1\)/));
  expect(ref("feature/x")).toBeTruthy();
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "" } });
  // The folder is still open, as it was before the filter.
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("true");
  expect(ref("feature/x")).toBeTruthy();
  cleanup();
  setup();
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("true");
  // Enter and Space do nothing under a filter either.
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "feature" } });
  fireEvent.keyDown(folder(/^feature \(1\)/), { key: "Enter" });
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "" } });
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("true");
});

test("folder state is kept per repo", () => {
  setup(none, data, null, "/repo-a");
  fireEvent.click(folder(/^feature \(1\)/));
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("false");
  cleanup();
  setup(none, data, null, "/repo-b");
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("true");
  expect(ref("feature/x")).toBeTruthy();
  cleanup();
  setup(none, data, null, "/repo-a");
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("false");
});

test("old unprefixed folder state reads as empty", () => {
  localStorage.setItem("gitlane.sidebar.folders", JSON.stringify({ "local:feature": true }));
  setup();
  expect(folder(/^feature \(1\)/).getAttribute("aria-expanded")).toBe("true");
});

test("a Local feature folder and a Remote feature folder keep separate state", () => {
  setup();
  fireEvent.click(folder(/^feature \(1\)/, 0));
  expect(folder(/^feature \(1\)/, 0).getAttribute("aria-expanded")).toBe("false");
  expect(folder(/^feature \(1\)/, 1).getAttribute("aria-expanded")).toBe("true");
  expect(ref("origin/feature/x")).toBeTruthy();
  cleanup();
  setup();
  expect(folder(/^feature \(1\)/, 0).getAttribute("aria-expanded")).toBe("false");
  expect(folder(/^feature \(1\)/, 1).getAttribute("aria-expanded")).toBe("true");
  fireEvent.click(folder(/^feature \(1\)/, 1));
  expect(folder(/^feature \(1\)/, 0).getAttribute("aria-expanded")).toBe("false");
  expect(folder(/^feature \(1\)/, 1).getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(folder(/^feature \(1\)/, 0));
  expect(folder(/^feature \(1\)/, 0).getAttribute("aria-expanded")).toBe("true");
  expect(folder(/^feature \(1\)/, 1).getAttribute("aria-expanded")).toBe("false");
});

test("remote a's folder b and the remote a/b keep separate state", () => {
  const collide: SidePanelData = {
    ...data,
    local: [],
    remote: [
      { name: "a/b/x", full: "refs/remotes/a/b/x", remote: "a", sha: "a1" },
      { name: "a/b/y", full: "refs/remotes/a/b/y", remote: "a/b", sha: "b2" },
    ],
  };
  const expanded = (name: RegExp) => folder(name).getAttribute("aria-expanded");
  setup(none, collide);
  const childB = /^b \(1\)/; // the folder `b` under remote `a`
  const remoteAB = /^a\/b \(1\)/; // the remote `a/b` itself
  expect(expanded(childB)).toBe("true");
  expect(expanded(remoteAB)).toBe("true");
  fireEvent.click(folder(childB));
  expect(expanded(childB)).toBe("false");
  expect(expanded(remoteAB)).toBe("true");
  cleanup();
  setup(none, collide);
  expect(expanded(childB)).toBe("false");
  expect(expanded(remoteAB)).toBe("true");
  fireEvent.click(folder(remoteAB));
  expect(expanded(childB)).toBe("false");
  expect(expanded(remoteAB)).toBe("false");
  cleanup();
  setup(none, collide);
  expect(expanded(childB)).toBe("false");
  expect(expanded(remoteAB)).toBe("false");
  fireEvent.click(folder(childB));
  expect(expanded(childB)).toBe("true");
  expect(expanded(remoteAB)).toBe("false");
  const keys = Object.keys(JSON.parse(localStorage.getItem("gitlane.sidebar.folders")!));
  expect(keys).toContain("remote:/repo\u0000a/b");
  expect(keys).not.toContain("remote:/repo\u0000a\u0000b");
});
