import type { HeadState, TabView } from "../types";

export function headText(head: HeadState): string {
  switch (head.kind) {
    case "Branch":
      return head.name;
    case "Detached":
      return `detached at ${head.sha.slice(0, 7)}`;
    case "Unborn":
      return `${head.name} (no commits yet)`;
  }
}

export function RepoPlaceholder({ tab }: { tab: TabView }) {
  if (!tab.repo) {
    return (
      <div className="repo-body error">
        <p>{tab.error}</p>
        <p className="path">{tab.path}</p>
      </div>
    );
  }
  return (
    <div className="repo-body">
      <h2>{tab.repo.name}</h2>
      <p className="path">{tab.repo.root}</p>
      <p className="head">{headText(tab.repo.head)}</p>
    </div>
  );
}
