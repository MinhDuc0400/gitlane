// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { TabStrip } from "./TabStrip";
import type { TabView } from "../types";

afterEach(cleanup);

const tabs: TabView[] = [
  {
    path: "/code/alpha",
    repo: {
      root: "/code/alpha",
      git_dir: "/code/alpha/.git",
      name: "alpha",
      head: { kind: "Branch", name: "main" },
    },
    error: null,
  },
  { path: "/code/gone", repo: null, error: "Not a Git repository: /code/gone" },
];

test("renders tabs, marks active, wires close and add", () => {
  const onSelect = vi.fn();
  const onClose = vi.fn();
  const onAdd = vi.fn();
  render(<TabStrip tabs={tabs} active={0} onSelect={onSelect} onClose={onClose} onAdd={onAdd} />);

  expect(screen.getByText("alpha")).toBeInTheDocument();
  expect(screen.getByText(/gone/)).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: /alpha/ })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tab", { name: /gone/ })).toHaveAttribute("aria-selected", "false");

  fireEvent.click(screen.getByRole("button", { name: "Close gone" }));
  expect(onClose).toHaveBeenCalledWith("/code/gone");
  expect(onSelect).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("tab", { name: /gone/ }));
  expect(onSelect).toHaveBeenCalledWith("/code/gone");

  fireEvent.click(screen.getByRole("button", { name: "Open repository" }));
  expect(onAdd).toHaveBeenCalled();
});

test("right-click reports the tab", () => {
  const onContextMenu = vi.fn();
  render(
    <TabStrip tabs={tabs} active={0} onSelect={vi.fn()} onClose={vi.fn()} onAdd={vi.fn()} onContextMenu={onContextMenu} />,
  );
  fireEvent.contextMenu(screen.getByText("alpha"));
  expect(onContextMenu).toHaveBeenCalledWith(tabs[0]);
});
