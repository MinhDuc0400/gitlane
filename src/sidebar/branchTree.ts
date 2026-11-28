export type BranchNode =
  { kind: "folder"; name: string; path: string; children: BranchNode[] } | { kind: "branch"; name: string; full: string };

/**
 * Groups names into folders on "/". Order is the input's: a folder sits where its first branch
 * was. Git cannot hold a branch `a` next to a branch `a/b`, so a name is never both.
 */
export function groupBranches(names: string[]): BranchNode[] {
  const root: BranchNode[] = [];
  const folders = new Map<string, Extract<BranchNode, { kind: "folder" }>>();
  for (const full of names) {
    const parts = full.split("/");
    let level = root;
    let path = "";
    for (const part of parts.slice(0, -1)) {
      path = path === "" ? part : `${path}/${part}`;
      let node = folders.get(path);
      if (!node) {
        node = { kind: "folder", name: part, path, children: [] };
        folders.set(path, node);
        level.push(node);
      }
      level = node.children;
    }
    level.push({ kind: "branch", name: parts[parts.length - 1], full });
  }
  return root;
}

/** The branches under a node, at any depth. */
export function countBranches(node: BranchNode): number {
  return node.kind === "branch" ? 1 : node.children.reduce((n, c) => n + countBranches(c), 0);
}
