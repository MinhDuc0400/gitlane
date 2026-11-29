import { formatKey, keyOf } from "../keys/actions";
import type { SidePanelData } from "../types";

interface Props {
  data: SidePanelData | null;
  onExpand: () => void;
}

/** What the collapsed side panel shows: one button per section, with its count. Any button expands the panel. */
export function SideStrip({ data, onExpand }: Props) {
  const shortcut = formatKey(keyOf("toggleSidebar"));
  const sections: { key: string; glyph: string; label: string; count: number | null }[] = [
    { key: "local", glyph: "⎇", label: "Local branches", count: data ? data.local.length : null },
    { key: "remote", glyph: "☁", label: "Remote branches", count: data ? data.remote.length : null },
    { key: "tags", glyph: "⚑", label: "Tags", count: data ? data.tags.length : null },
    { key: "stashes", glyph: "≡", label: "Stashes", count: data ? data.stashes.length : null },
    { key: "worktrees", glyph: "▣", label: "Worktrees", count: data ? data.worktrees.length : null },
  ];
  return (
    <div className="side-strip" role="toolbar" aria-label="Side panel, collapsed" aria-orientation="vertical">
      <button className="ss-btn ss-expand" data-side-toggle aria-label="Show side panel" title={`Show side panel (${shortcut})`} onClick={onExpand}>
        <span aria-hidden="true">»</span>
      </button>
      {sections.map((s) => (
        <button
          key={s.key}
          className="ss-btn"
          aria-label={s.count === null ? s.label : `${s.label}, ${s.count}`}
          title={s.count === null ? s.label : `${s.label} (${s.count})`}
          onClick={onExpand}
        >
          <span aria-hidden="true">{s.glyph}</span>
          {s.count !== null && (
            <span className="ss-count" aria-hidden="true">
              {s.count}
            </span>
          )}
        </button>
      ))}
    </div>
  );
}
