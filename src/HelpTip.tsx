import { useEffect, useRef, useState } from "react";
import { HELP, hoverText, type HelpCopy, type HelpId } from "./helpText";

/** Hover tooltip plus a clickable circled i that says what an option does and does not do. */
export function HelpTip({
  id,
  label,
  does,
  doesNot,
  touchesDisk,
  usesNetwork,
  networkNote,
}: {
  id?: HelpId;
  label?: string;
  does?: string;
  doesNot?: string;
  touchesDisk?: boolean;
  usesNetwork?: boolean;
  networkNote?: string;
}) {
  const copy: HelpCopy = id
    ? HELP[id]
    : {
        label: label ?? "",
        does: does ?? "",
        doesNot: doesNot ?? "",
        touchesDisk: !!touchesDisk,
        usesNetwork: !!usesNetwork,
        networkNote,
      };
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState({ top: 0, left: 0 });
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
  const tip = hoverText(copy);
  return (
    <span className="helptip" ref={box}>
      <button
        type="button"
        className="help-i"
        title={tip}
        aria-label={"Help: " + copy.label}
        aria-expanded={open}
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          setOpen((v) => {
            const next = !v;
            if (next && box.current) {
              const r = box.current.getBoundingClientRect();
              const width = 288;
              setPos({
                top: Math.min(r.bottom + 4, window.innerHeight - 160),
                left: Math.max(8, Math.min(r.left, window.innerWidth - width - 8)),
              });
              window.dispatchEvent(new CustomEvent("tunecraft-helptip", { detail: box.current }));
            }
            return next;
          });
        }}
      >
        i
      </button>
      {open && (
        <span className="help-pop" role="dialog" style={{ top: pos.top, left: pos.left }}>
          <strong>{copy.label}</strong>
          <span>{copy.does}</span>
          <span>{copy.doesNot}</span>
          <span className="muted">
            Touches disk: {copy.touchesDisk ? "Yes" : "No"} · Network: {copy.usesNetwork ? "Yes" : "No"}
          </span>
          {copy.networkNote && <span className="muted">{copy.networkNote}</span>}
        </span>
      )}
    </span>
  );
}

/** Hover title for a control that also has a circled-i, or for a control that only needs hover text. */
export function helpTitle(id: HelpId): string {
  return hoverText(HELP[id]);
}
