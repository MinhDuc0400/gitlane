import { expect, test, vi } from "vitest";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn(async () => true) }));

import { ask } from "@tauri-apps/plugin-dialog";
import { confirmAction } from "./confirm";

test("confirmAction asks with a warning and our labels", async () => {
  expect(await confirmAction("Discard all changes?", "Discard")).toBe(true);
  expect(ask).toHaveBeenCalledWith("Discard all changes?", {
    title: "Gitlane",
    kind: "warning",
    okLabel: "Discard",
    cancelLabel: "Cancel",
  });
});
