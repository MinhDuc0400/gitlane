import { ask } from "@tauri-apps/plugin-dialog";

/** Native confirmation for a destructive action; true when the user chose `okLabel`. */
export const confirmAction = (message: string, okLabel: string): Promise<boolean> =>
  ask(message, { title: "Gitlane", kind: "warning", okLabel, cancelLabel: "Cancel" });
