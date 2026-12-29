import { useEffect, useRef, useState } from "react";

/** Hover tooltip plus a clickable circled i that says what an option does and does not do. */
export function HelpTip({
  label,
  does,
  doesNot,
  touchesDisk,
  usesNetwork,
  networkNote,
}: {
  label: string;
  does: string;
  doesNot: string;
  touchesDisk: boolean;
  usesNetwork: boolean;
  networkNote?: string;
}) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const closeOthers = (e: Event) => {
      if ((e as CustomEvent<HTMLSpanElement | null>).detail !== box.current) setOpen(false);
    };
    window.addEventListener("tunecraft-helptip", closeOthers);
    return () => window.removeEventListener("tunecraft-helptip", closeOthers);
  }, []);
  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);
  const tip = `${does} ${doesNot} Touches disk: ${touchesDisk ? "Yes" : "No"}. Network: ${usesNetwork ? "Yes" : "No"}.${networkNote ? " " + networkNote : ""}`;
  return (
    <span className="helptip" ref={box}>
      <button
        type="button"
        className="help-i"
        title={tip}
        aria-label={"Help: " + label}
        aria-expanded={open}
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          setOpen((v) => {
            const next = !v;
            if (next) window.dispatchEvent(new CustomEvent("tunecraft-helptip", { detail: box.current }));
            return next;
          });
        }}
      >
        i
      </button>
      {open && (
        <span className="help-pop" role="dialog">
          <strong>{label}</strong>
          <span>{does}</span>
          <span>{doesNot}</span>
          <span className="muted">
            Touches disk: {touchesDisk ? "Yes" : "No"} · Network: {usesNetwork ? "Yes" : "No"}
          </span>
          {networkNote && <span className="muted">{networkNote}</span>}
        </span>
      )}
    </span>
  );
}
