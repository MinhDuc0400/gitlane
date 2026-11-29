import { platform } from "./keys/platform";

/**
 * `root` and the repo-relative `rel` (git always spells it with `/`) as one path in the host's
 * own style: backslashes on Windows (platform "other"), where Explorer's select and Notepad need
 * them, forward slashes elsewhere. A trailing separator on `root` is not doubled.
 */
export function joinPath(root: string, rel: string): string {
  if (platform() === "other") {
    return `${root.replace(/[\\/]+$/, "")}\\${rel.replace(/\//g, "\\")}`;
  }
  return `${root.replace(/\/+$/, "")}/${rel}`;
}

/** Menu label of the "show this file in the file manager" item. */
export function revealLabel(): string {
  return platform() === "other" ? "Show in Explorer" : "Reveal in Finder";
}
