import { isWide } from "../diff/split";

/** `tab-size` of `.bl-code` in App.css (the CSS default); the two must change together. */
export const TAB_SIZE = 8;

/**
 * The width, in monospace columns, of the widest line as `.bl-code` draws it, plus one column of
 * slack; 0 for no lines. A trailing `\r` is not drawn, tabs go to the next multiple of
 * {@link TAB_SIZE}, wide (East Asian, emoji) characters count 2 and every other code point 1.
 * Zero-width and combining characters are over-counted, which only leaves spare room.
 */
export function maxDisplayColumns(lines: string[]): number {
  if (lines.length === 0) return 0;
  let widest = 0;
  for (const line of lines) {
    // Below U+0900 nothing is wide: the cheap path for code.
    let cols = 0;
    const end = line.endsWith("\r") ? line.length - 1 : line.length;
    for (let i = 0; i < end; i++) {
      const c = line.charCodeAt(i);
      if (c === 9) cols = (Math.floor(cols / TAB_SIZE) + 1) * TAB_SIZE;
      else if (c < 0x900) cols++;
      else {
        const cp = line.codePointAt(i)!;
        if (cp > 0xffff) i++;
        cols += isWide(cp) ? 2 : 1;
      }
    }
    if (cols > widest) widest = cols;
  }
  return widest + 1;
}
