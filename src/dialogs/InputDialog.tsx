import { useCallback, useEffect, useRef, useState } from "react";
import { trapTab } from "./focusTrap";

export interface PromptField {
  name: string;
  label: string;
  initial?: string;
  placeholder?: string;
  multiline?: boolean;
  optional?: boolean;
}
export interface PromptSpec {
  title: string;
  fields: PromptField[];
  checkbox?: { name: string; label: string; initial: boolean };
  okLabel: string;
}
export type PromptValues = Record<string, string | boolean>;
export type Prompt = (spec: PromptSpec) => Promise<PromptValues | null>;

/** Text values are trimmed at the ends; a multiline value keeps its inner newlines. */
function InputDialog({ spec, onDone }: { spec: PromptSpec; onDone: (v: PromptValues | null) => void }) {
  const [values, setValues] = useState<Record<string, string>>(() =>
    Object.fromEntries(spec.fields.map((f) => [f.name, f.initial ?? ""])),
  );
  const [checked, setChecked] = useState(spec.checkbox?.initial ?? false);
  const first = useRef<HTMLInputElement | HTMLTextAreaElement>(null);
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => {
    first.current?.focus();
    first.current?.select();
  }, []);

  const valid = spec.fields.every((f) => f.optional || values[f.name].trim() !== "");
  const submit = () => {
    if (!valid) return;
    const out: PromptValues = Object.fromEntries(spec.fields.map((f) => [f.name, values[f.name].trim()]));
    if (spec.checkbox) out[spec.checkbox.name] = checked;
    onDone(out);
  };

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onDone(null)}>
      <form
        ref={form}
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-label={spec.title}
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
        onKeyDown={(e) => {
          trapTab(e, form.current);
          if (e.key === "Escape") {
            e.preventDefault();
            onDone(null);
          } else if (e.key === "Enter" && !e.nativeEvent.isComposing && e.keyCode !== 229 && e.target instanceof HTMLInputElement && e.target.type === "text") {
            e.preventDefault();
            submit();
          }
        }}
      >
        <h2>{spec.title}</h2>
        {spec.fields.map((f, i) => {
          const common = {
            id: `prompt-${f.name}`,
            value: values[f.name],
            placeholder: f.placeholder,
            onChange: (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) =>
              setValues((v) => ({ ...v, [f.name]: e.target.value })),
          };
          return (
            <div className="modal-field" key={f.name}>
              <label htmlFor={common.id}>{f.label}</label>
              {f.multiline ? (
                <textarea {...common} rows={4} ref={i === 0 ? (first as React.RefObject<HTMLTextAreaElement>) : undefined} />
              ) : (
                <input {...common} type="text" ref={i === 0 ? (first as React.RefObject<HTMLInputElement>) : undefined} />
              )}
            </div>
          );
        })}
        {spec.checkbox && (
          <label className="modal-check">
            <input type="checkbox" checked={checked} onChange={(e) => setChecked(e.target.checked)} />
            {spec.checkbox.label}
          </label>
        )}
        <div className="modal-buttons">
          <button type="button" onClick={() => onDone(null)}>
            Cancel
          </button>
          <button type="submit" className="primary" disabled={!valid}>
            {spec.okLabel}
          </button>
        </div>
      </form>
    </div>
  );
}

let nextId = 0;

/** `prompt(spec)` opens the modal rendered by `host`; it resolves with the values or `null`. */
export function usePrompt(): { prompt: Prompt; host: JSX.Element | null } {
  const [open, setOpen] = useState<{ id: number; spec: PromptSpec; resolve: (v: PromptValues | null) => void } | null>(null);
  const current = useRef(open);
  current.current = open;

  const prompt = useCallback<Prompt>(
    (spec) =>
      new Promise((resolve) => {
        // A second prompt replaces the first, which counts as cancelled.
        current.current?.resolve(null);
        setOpen({ id: ++nextId, spec, resolve });
      }),
    [],
  );

  const host = open ? (
    <InputDialog
      key={open.id}
      spec={open.spec}
      onDone={(v) => {
        open.resolve(v);
        setOpen(null);
      }}
    />
  ) : null;
  return { prompt, host };
}
