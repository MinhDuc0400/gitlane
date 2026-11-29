/** `w` rounded and held between `min` and `max` (a `max` below `min` gives `min`). */
export function clampWidth(w: number, min: number, max: number): number {
  const hi = Math.max(min, max);
  if (!Number.isFinite(w)) return min;
  return Math.round(Math.min(Math.max(w, min), hi));
}

/** A saved panel width, or `def` when nothing usable was saved or storage is unavailable. */
export function loadWidth(key: string, def: number, min: number, max: number): number {
  try {
    const raw = localStorage.getItem(key);
    if (raw === null) return def;
    const n = Number(raw);
    return Number.isFinite(n) ? clampWidth(n, min, max) : def;
  } catch {
    return def;
  }
}

export function saveWidth(key: string, width: number): void {
  try {
    localStorage.setItem(key, String(Math.round(width)));
  } catch {
    // The width just is not remembered.
  }
}
