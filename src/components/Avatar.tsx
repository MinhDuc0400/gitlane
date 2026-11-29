import { identicon, identiconPath } from "./identicon";

/**
 * The author's identicon. Decorative: the name is always written next to it, so it is hidden from
 * assistive technology.
 */
export function Avatar({ name, size = 16 }: { name: string; size?: number }) {
  const { cells, hue } = identicon(name);
  return (
    <svg
      className="avatar"
      width={size}
      height={size}
      viewBox="-0.5 -0.5 6 6"
      aria-hidden="true"
      focusable="false"
      style={{ color: `hsl(${hue} 60% 66%)` }}
    >
      <path d={identiconPath(cells)} fill="currentColor" />
    </svg>
  );
}
