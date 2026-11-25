import type { TabView } from "../types";

interface Props {
  tabs: TabView[];
  active: number | null;
  onSelect: (path: string) => void;
  onClose: (path: string) => void;
  onAdd: () => void;
  onContextMenu?: (tab: TabView) => void;
}

export function tabLabel(tab: TabView): string {
  if (tab.repo) return tab.repo.name;
  const parts = tab.path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? tab.path;
}

export function TabStrip({ tabs, active, onSelect, onClose, onAdd, onContextMenu }: Props) {
  return (
    <div className="tab-strip" role="tablist">
      {tabs.map((tab, i) => (
        <div
          key={tab.path}
          className={`tab${i === active ? " active" : ""}`}
          onContextMenu={(e) => {
            if (!onContextMenu) return;
            e.preventDefault();
            onContextMenu(tab);
          }}
        >
          <button
            role="tab"
            className="tab-label"
            aria-selected={i === active}
            title={tab.path}
            onClick={() => onSelect(tab.path)}
          >
            {tab.error && <span aria-hidden="true">⚠ </span>}
            {tabLabel(tab)}
          </button>
          <button
            className="tab-close"
            aria-label={`Close ${tabLabel(tab)}`}
            onClick={() => onClose(tab.path)}
          >
            ×
          </button>
        </div>
      ))}
      <button className="tab-add" aria-label="Open repository" onClick={onAdd}>
        +
      </button>
    </div>
  );
}
