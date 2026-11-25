import type { RefKind, RefLabel } from "../types";

const KIND_CLASS: Record<RefKind, string> = {
  LocalBranch: "local",
  RemoteBranch: "remote",
  Tag: "tag",
  DetachedHead: "head",
};

export function RefPill({ label }: { label: RefLabel }) {
  const cls = `pill ${KIND_CLASS[label.kind]}${label.is_head ? " current" : ""}`;
  return (
    <span className={cls} title={label.full}>
      {label.kind === "DetachedHead" ? "HEAD" : label.name}
    </span>
  );
}

/** The first two labels, then `+N` with the rest listed in its tooltip. */
export function RefPills({ refs }: { refs: RefLabel[] }) {
  const rest = refs.slice(2);
  return (
    <>
      {refs.slice(0, 2).map((r) => (
        <RefPill key={r.full} label={r} />
      ))}
      {rest.length > 0 && (
        <span className="pill more" title={rest.map((r) => r.name).join(", ")}>
          +{rest.length}
        </span>
      )}
    </>
  );
}
