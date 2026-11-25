import { Menu } from "@tauri-apps/api/menu";

export interface MenuEntry {
  label: string;
  /** Absent for a separator and for a submenu. */
  action?: () => void;
  enabled?: boolean;
  /** A native submenu. */
  items?: MenuEntry[];
  separator?: boolean;
}

// The previous menu is released when the next one opens: its item actions may still be
// delivered after `popup()` resolves, so it is not closed straight away.
let open: Menu | null = null;

type NativeItem =
  | { item: "Separator" }
  | { text: string; enabled: boolean; items: NativeItem[] }
  | { text: string; enabled: boolean; action: () => void };

const toNative = (i: MenuEntry): NativeItem =>
  i.separator
    ? { item: "Separator" }
    : i.items
      ? { text: i.label, enabled: i.enabled ?? true, items: i.items.map(toNative) }
      : { text: i.label, enabled: i.enabled ?? true, action: () => i.action?.() };

/** Shows a native context menu at the mouse position. */
export async function showContextMenu(items: MenuEntry[]): Promise<void> {
  const menu = await Menu.new({ items: items.map(toNative) });
  const previous = open;
  open = menu;
  void previous?.close();
  await menu.popup();
}
