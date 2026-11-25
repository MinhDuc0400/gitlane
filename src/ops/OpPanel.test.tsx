// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { OpPanel } from "./OpPanel";

afterEach(cleanup);

const lines = [
  { text: "running hook", stderr: false },
  { text: "warning: x", stderr: true },
];

test("shows lines and Cancel while running", () => {
  const onCancel = vi.fn();
  const onClose = vi.fn();
  render(<OpPanel state={{ label: "Committing", lines, running: true, error: null }} onCancel={onCancel} onClose={onClose} />);
  expect(screen.getByText("Committing")).toBeInTheDocument();
  expect(screen.getByText("running hook")).not.toHaveClass("stderr");
  expect(screen.getByText("warning: x")).toHaveClass("stderr");
  expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(onCancel).toHaveBeenCalled();
});

test("shows the error and Close after a failure", () => {
  const onClose = vi.fn();
  render(
    <OpPanel state={{ label: "Committing", lines, running: false, error: "hook failed" }} onCancel={vi.fn()} onClose={onClose} />,
  );
  expect(screen.getByRole("alert")).toHaveTextContent("hook failed");
  expect(screen.queryByRole("button", { name: "Cancel" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(onClose).toHaveBeenCalled();
});
