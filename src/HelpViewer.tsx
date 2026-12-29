import { useEffect, useMemo, useState } from "react";
import manual from "../docs/MANUAL.md?raw";
import { helpTitle } from "./HelpTip";
import { renderMarkdown, searchManual, splitManual } from "./markdown";

/** Offline, searchable help. Content is the bundled docs/MANUAL.md. */
export function HelpViewer({ onClose }: { onClose: () => void }) {
  const sections = useMemo(() => splitManual(manual), []);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(sections[0]?.id ?? "");
  const shown = useMemo(() => searchManual(sections, query), [sections, query]);
  const current = shown.find((s) => s.id === active) ?? shown[0] ?? sections[0];

  useEffect(() => {
    if (shown.length && !shown.some((s) => s.id === active)) setActive(shown[0].id);
  }, [shown, active]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal help-viewer" role="dialog" aria-label="Help" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <h2>Help</h2>
          <button type="button" onClick={onClose} title={helpTitle("help")}>
            Close
          </button>
        </div>
        <input
          className="help-search"
          type="search"
          placeholder="Search the manual"
          aria-label="Search the manual"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          autoFocus
        />
        <div className="help-layout">
          <nav className="help-toc" aria-label="Help topics">
            {shown.length === 0 && <p className="muted">No matching topics.</p>}
            {shown.map((s) => (
              <button
                key={s.id}
                type="button"
                className={current?.id === s.id ? "active" : ""}
                onClick={() => setActive(s.id)}
              >
                {s.title}
              </button>
            ))}
          </nav>
          <article
            className="help-body"
            dangerouslySetInnerHTML={{
              __html: current ? renderMarkdown("# " + current.title + "\n\n" + current.body) : "",
            }}
          />
        </div>
      </div>
    </div>
  );
}
