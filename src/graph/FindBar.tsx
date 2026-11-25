import { type RefObject, useEffect, useRef, useState } from "react";

export const FIND_DEBOUNCE_MS = 150;

/** Whether `row` is in `matches` (ascending, as `graphFind` returns them). */
export function isMatch(matches: number[], row: number): boolean {
  let lo = 0;
  let hi = matches.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (matches[mid] === row) return true;
    if (matches[mid] < row) lo = mid + 1;
    else hi = mid - 1;
  }
  return false;
}

interface Props {
  inputRef?: RefObject<HTMLInputElement>;
  /** `k of n`, `No matches`, or empty. */
  status: string;
  /** Called with the query once typing pauses. */
  onSearch: (query: string) => void;
  onNext: () => void;
  onPrev: () => void;
  onClose: () => void;
}

export function FindBar({ inputRef, status, onSearch, onNext, onPrev, onClose }: Props) {
  const [query, setQuery] = useState("");
  const timer = useRef<ReturnType<typeof setTimeout>>();
  const search = useRef(onSearch);
  search.current = onSearch;

  useEffect(() => () => clearTimeout(timer.current), []);

  const onChange = (value: string) => {
    setQuery(value);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => search.current(value), FIND_DEBOUNCE_MS);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") {
      e.preventDefault();
      if (e.shiftKey) onPrev();
      else onNext();
    } else if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    }
  };

  return (
    <div className="find-bar">
      <input
        ref={inputRef}
        type="search"
        aria-label="Find commits"
        placeholder="Find message or SHA"
        autoFocus
        value={query}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={onKeyDown}
      />
      <span className="find-status" aria-live="polite">
        {status}
      </span>
      <button aria-label="Previous match" onClick={onPrev}>
        ↑
      </button>
      <button aria-label="Next match" onClick={onNext}>
        ↓
      </button>
      <button aria-label="Close find" onClick={onClose}>
        ×
      </button>
    </div>
  );
}
