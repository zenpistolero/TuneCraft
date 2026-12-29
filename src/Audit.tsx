import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import type { ScanProblem } from "./types";
import { HelpTip } from "./HelpTip";

interface DupFile {
  path: string;
  size: number;
  bitrate: number | null;
  codec: string | null;
}
interface DupGroup {
  kind: string;
  hash: string;
  files: DupFile[];
  wastedBytes: number;
}
interface DupReport {
  exact: DupGroup[];
  audio: DupGroup[];
  exactWastedBytes: number;
  audioWastedBytes: number;
}

function fmtBytes(n: number): string {
  if (n < 1024) return n + " B";
  if (n < 1024 * 1024) return (n / 1024).toFixed(1) + " KB";
  return (n / (1024 * 1024)).toFixed(1) + " MB";
}

/** Duplicate groups and scan problems, with CSV / JSON export. */
export function Audit({ onClose }: { onClose: () => void }) {
  const [tab, setTab] = useState<"exact" | "audio" | "problems">("exact");
  const [dups, setDups] = useState<DupReport | null>(null);
  const [problems, setProblems] = useState<ScanProblem[] | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<DupReport>("ingest_duplicates").then(setDups).catch((e) => setError(String(e)));
    invoke<ScanProblem[]>("scan_problems", { offset: 0, limit: 5000 })
      .then(setProblems)
      .catch((e) => setError(String(e)));
  }, []);

  const exportReport = async (report: "problems" | "duplicates", format: "csv" | "json") => {
    const dest = await save({
      defaultPath: "tunecraft-" + report + "." + format,
      filters: [{ name: format.toUpperCase(), extensions: [format] }],
    });
    if (typeof dest !== "string") return;
    try {
      const text = await invoke<string>("ingest_export", { report, format });
      await invoke("export_text_file", { path: dest, text });
      setNote("Saved " + dest);
    } catch (e) {
      setError(String(e));
    }
  };

  const groups = tab === "exact" ? dups?.exact : tab === "audio" ? dups?.audio : [];

  return (
    <div className="modal-backdrop" onMouseDown={onClose}>
      <div className="modal problem-list" onMouseDown={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <h3>Duplicates & problems</h3>
          <HelpTip id="duplicates" />
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
        <p className="muted">
          Read-only reports. Exact duplicates share every byte. Audio-identical files share the
          recording even when tags or names differ. Nothing here deletes or rewrites music.
        </p>
        <div className="tabs">
          <button type="button" className={"tab" + (tab === "exact" ? " active" : "")} onClick={() => setTab("exact")}>
            Exact copies {dups ? "(" + dups.exact.length + ")" : ""}
          </button>
          <button type="button" className={"tab" + (tab === "audio" ? " active" : "")} onClick={() => setTab("audio")}>
            Same audio {dups ? "(" + dups.audio.length + ")" : ""}
          </button>
          <button type="button" className={"tab" + (tab === "problems" ? " active" : "")} onClick={() => setTab("problems")}>
            Problems {problems ? "(" + problems.length + ")" : ""}
          </button>
        </div>
        {error && <p className="error">{error}</p>}
        {note && <p className="muted">{note}</p>}
        <div className="ff-buttons">
          <button type="button" onClick={() => void exportReport(tab === "problems" ? "problems" : "duplicates", "csv")}>
            Export CSV
          </button>
          <button type="button" onClick={() => void exportReport(tab === "problems" ? "problems" : "duplicates", "json")}>
            Export JSON
          </button>
          {dups && tab !== "problems" && (
            <span className="muted">
              Wasted: {fmtBytes(tab === "exact" ? dups.exactWastedBytes : dups.audioWastedBytes)}
            </span>
          )}
        </div>
        {tab !== "problems" && groups && groups.length === 0 && <p>No duplicate groups.</p>}
        {tab !== "problems" &&
          groups?.map((g) => (
            <div key={g.kind + g.hash} className="dup-group">
              <div className="muted">
                {g.files.length} files · wasted {fmtBytes(g.wastedBytes)}
              </div>
              <ul className="problems">
                {g.files.map((f) => (
                  <li key={f.path}>
                    <span className="path" title={f.path}>
                      {f.path}
                    </span>
                    <span className="muted">
                      {fmtBytes(f.size)}
                      {f.codec ? " · " + f.codec : ""}
                      {f.bitrate ? " · " + f.bitrate + " kbps" : ""}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        {tab === "problems" && problems && problems.length === 0 && <p>No problem files.</p>}
        {tab === "problems" && problems && problems.length > 0 && (
          <ul className="problems">
            {problems.map((p) => (
              <li key={p.path}>
                <span className="reason">{p.reason}</span>
                <span className="path" title={p.path}>
                  {p.path}
                </span>
                {p.detail && <span className="muted">{p.detail}</span>}
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
