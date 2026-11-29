/**
 * A GitHub-style identicon: a left-right mirrored 5x5 grid of blocks and a hue, both derived from a
 * hash of the name. The same name always gives the same picture, and nothing leaves the machine.
 */
export interface Identicon {
  /** `cells[row][col]`, true where a block is drawn. Always mirrored: `cells[r][c] === cells[r][4 - c]`. */
  cells: boolean[][];
  /** 0 to 359. */
  hue: number;
}

/** 32-bit FNV-1a over the UTF-16 code units, then a murmur-style finaliser so low bits mix well. */
function hash32(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  h ^= h >>> 16;
  h = Math.imul(h, 0x85ebca6b);
  h ^= h >>> 13;
  h = Math.imul(h, 0xc2b2ae35);
  h ^= h >>> 16;
  return h >>> 0;
}

/** Used when the hash happens to switch every block off, so no avatar is ever blank. */
const FALLBACK_BITS = 0b010_111_010_111_010;

/** Names that differ only in case or surrounding space are the same person. */
export function avatarKey(name: string): string {
  return name.normalize("NFC").trim().toLowerCase();
}

export function identicon(name: string): Identicon {
  const h = hash32(avatarKey(name));
  const bits = (h & 0x7fff) === 0 ? FALLBACK_BITS : h & 0x7fff;
  const hue = (h >>> 15) % 360;
  const cells: boolean[][] = [];
  for (let r = 0; r < 5; r++) {
    const row = new Array<boolean>(5).fill(false);
    for (let c = 0; c < 3; c++) {
      const on = ((bits >> (r * 3 + c)) & 1) === 1;
      row[c] = on;
      row[4 - c] = on;
    }
    cells.push(row);
  }
  return { cells, hue };
}

/** SVG path data (unit squares) for the blocks of `cells`. */
export function identiconPath(cells: boolean[][]): string {
  let d = "";
  cells.forEach((row, y) =>
    row.forEach((on, x) => {
      if (on) d += `M${x} ${y}h1v1h-1z`;
    }),
  );
  return d;
}
