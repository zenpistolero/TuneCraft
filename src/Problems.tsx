import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import type { ScanProblem } from "./types";
import { HelpTip } from "./HelpTip";

function lines(rows: ScanProblem[]): string {
  return rows
    .map((p) => (p.detail ? p.reason + "\t" + p.path + "\t" + p.detail : p.reason + "\t" + p.path))
    .join("\n");
}

/** The files the last scan skipped or only partly read. */
export function Problems({ onClose }: { onClose: () => void }) {
  const [rows, setRows] = useState<ScanProblem[] | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<ScanProblem[]>("scan_problems", { offset: 0, limit: 5000 })
      .then(setRows)
      .catch((e) => setError(String(e)));
  }, []);

  const copy = () => {
    if (!rows) return;
    navigator.clipboard.writeText(lines(rows)).then(
      () => setNote("Copied " + rows.length + " line(s)"),
      () => setError("Could not copy to the clipboard"),
    );
  };

  const exportFile = async () => {
    const dest = await save({
      defaultPath: "tunecraft-problems.txt",
      filters: [{ name: "Text", extensions: ["txt"] }],
    });
    if (typeof dest !== "string") return;
    invoke<number>("export_scan_problems", { path: dest })
      .then((n) => setNote("Saved " + n + " file(s)"))
      .catch((e) => setError(String(e)));
  };

  return (
    <div className="modal-backdrop" onMouseDown={onClose}>
      <div className="modal problem-list" onMouseDown={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <h3>Problem files</h3>
          <HelpTip id="problems" />
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
        <p className="muted">
          Files the scan skipped, or added with only some of their tags. Nothing here is written back to your music.
        </p>
        {error && <p className="error">{error}</p>}
        {note && <p className="muted">{note}</p>}
        {rows && rows.length === 0 && <p>No problem files.</p>}
        {rows && rows.length > 0 && (
          <>
            <div className="ff-buttons">
              <button type="button" onClick={copy}>
                Copy
              </button>
              <button type="button" onClick={exportFile}>
                Export…
              </button>
              <button
                type="button"
                onClick={() => {
                  void save({ defaultPath: "tunecraft-problems.csv", filters: [{ name: "CSV", extensions: ["csv"] }] }).then((dest) => {
                    if (typeof dest !== "string") return;
                    invoke<string>("ingest_export", { report: "problems", format: "csv" })
                      .then((text) => invoke("export_text_file", { path: dest, text }))
                      .then(() => setNote("Saved CSV"))
                      .catch((e) => setError(String(e)));
                  });
                }}
              >
                Export CSV
              </button>
              <button
                type="button"
                onClick={() => {
                  void save({ defaultPath: "tunecraft-problems.json", filters: [{ name: "JSON", extensions: ["json"] }] }).then((dest) => {
                    if (typeof dest !== "string") return;
                    invoke<string>("ingest_export", { report: "problems", format: "json" })
                      .then((text) => invoke("export_text_file", { path: dest, text }))
                      .then(() => setNote("Saved JSON"))
                      .catch((e) => setError(String(e)));
                  });
                }}
              >
                Export JSON
              </button>
              <span className="muted">{rows.length} file(s)</span>
            </div>
            <ul className="problems">
              {rows.map((p) => (
                <li key={p.path}>
                  <span className="reason">{p.reason}</span>
                  <span className="path" title={p.path}>
                    {p.path}
                  </span>
                  {p.detail && <span className="muted">{p.detail}</span>}
                </li>
              ))}
            </ul>
          </>
        )}
      </div>
    </div>
  );
}
