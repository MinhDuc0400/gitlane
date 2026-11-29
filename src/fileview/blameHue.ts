/** A stable hue (0 to 359) for a commit: its first six hex digits modulo 360; 0 for anything else. */
export function shaHue(sha: string): number {
  const head = sha.slice(0, 6);
  return /^[0-9a-f]{6}$/i.test(head) ? parseInt(head, 16) % 360 : 0;
}
