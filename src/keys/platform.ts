/** Which modifier family the shortcuts use: ⌘ on a Mac, Ctrl on Windows and Linux. */
export type Platform = "mac" | "other";

let override: Platform | null = null;

/** `"other"` when the user agent names Windows or Linux; otherwise `"mac"`. */
export function platform(): Platform {
  if (override) return override;
  const ua = typeof navigator === "undefined" ? "" : (navigator.userAgent ?? "");
  return /windows|linux/i.test(ua) ? "other" : "mac";
}

/** Tests pin the platform here; `null` goes back to reading the user agent. */
export function setPlatformForTest(p: Platform | null): void {
  override = p;
}

/** Whether the platform's `mod` key is down: ⌘ (`metaKey`) on a Mac, Ctrl (`ctrlKey`) elsewhere. */
export function modPressed(e: KeyboardEvent): boolean {
  return platform() === "mac" ? e.metaKey : e.ctrlKey;
}
