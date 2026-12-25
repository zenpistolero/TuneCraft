import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { HelpTip } from "./HelpTip";

export interface Capability {
  id: string;
  label: string;
  kind: string;
  default: unknown;
  description: string;
  does: string;
  does_not: string;
  touches_disk: boolean;
  uses_network: boolean;
  implemented: boolean;
  section?: string | null;
}

interface Caps {
  philosophy: string;
  presets: Capability[];
  options: Capability[];
  runtime: { ffmpeg: boolean; os: string; drive_roots: string[] };
}

export interface IngestOpts {
  preset: string;
  scope: string;
  paths: string[];
  recursive: boolean;
  skip_offline: boolean;
  ignore_hidden: boolean;
  follow_symlinks: boolean;
  watch_folders: boolean;
  import_library_xml: boolean;
  import_m3u: boolean;
  file_touch: string;
  read_tags: boolean;
  filename_salvage: boolean;
  replaygain: boolean;
  local_art: boolean;
  online_art: boolean;
  integrity_depth: string;
  audio_hash: boolean;
  file_hash: boolean;
  flag_drm: boolean;
  flag_unsupported: boolean;
  export_reports: boolean;
}

const DEFAULTS: IngestOpts = {
  preset: "zero_touch",
  scope: "library",
  paths: [],
  recursive: true,
  skip_offline: true,
  ignore_hidden: true,
  follow_symlinks: false,
  watch_folders: true,
  import_library_xml: false,
  import_m3u: false,
  file_touch: "zero_touch",
  read_tags: true,
  filename_salvage: true,
  replaygain: true,
  local_art: true,
  online_art: false,
  integrity_depth: "fast",
  audio_hash: true,
  file_hash: false,
  flag_drm: true,
  flag_unsupported: true,
  export_reports: false,
};

function applyPreset(id: string): IngestOpts {
  const next = { ...DEFAULTS, preset: id };
  if (id === "health_audit") {
    next.integrity_depth = "deep";
    next.file_hash = true;
    next.export_reports = true;
  } else if (id === "catalog_online_art") {
    next.online_art = true;
  }
  return next;
}

function Badge({ cap }: { cap: Capability }) {
  return (
    <span className="badges">
      <span className={"badge " + (cap.touches_disk ? "warn" : "ok")}>
        Touches disk: {cap.touches_disk ? "Yes" : "No"}
      </span>
      <span className={"badge " + (cap.uses_network ? "warn" : "ok")}>
        Network: {cap.uses_network ? "Yes" : "No"}
      </span>
      {!cap.implemented && <span className="badge">Coming soon</span>}
    </span>
  );
}

function Tip({ cap }: { cap: Capability }) {
  return (
    <HelpTip
      label={cap.label}
      does={cap.does}
      doesNot={cap.does_not}
      touchesDisk={cap.touches_disk}
      usesNetwork={cap.uses_network}
    />
  );
}

export function IngestPanel({
  libraryFolders,
  onClose,
  onStarted,
  onError,
}: {
  libraryFolders: string[];
  onClose: () => void;
  onStarted: () => void;
  onError: (e: unknown) => void;
}) {
  const [caps, setCaps] = useState<Caps | null>(null);
  const [mode, setMode] = useState<"basic" | "advanced">("basic");
  const [opts, setOpts] = useState<IngestOpts>(DEFAULTS);
  const [plan, setPlan] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    invoke<Caps>("ingest_capabilities").then(setCaps).catch(onError);
  }, [onError]);

  const byId = useMemo(() => {
    const m = new Map<string, Capability>();
    caps?.options.forEach((o) => m.set(o.id, o));
    caps?.presets.forEach((o) => m.set(o.id, o));
    return m;
  }, [caps]);

  const set = (patch: Partial<IngestOpts>) => setOpts((o) => ({ ...o, ...patch }));

  const pickFolder = async () => {
    const picked = await open({ directory: true, multiple: false });
    if (typeof picked === "string") set({ scope: "folder", paths: [picked] });
  };

  const pickDrive = async () => {
    const roots = caps?.runtime.drive_roots ?? [];
    if (roots.length === 1) {
      set({ scope: "drive", paths: [roots[0]] });
      return;
    }
    const picked = await open({ directory: true, multiple: false, defaultPath: roots[0] });
    if (typeof picked === "string") set({ scope: "drive", paths: [picked] });
  };

  const runPlan = () => {
    setBusy(true);
    invoke<Record<string, unknown>>("ingest_plan", { options: opts })
      .then((p) => {
        setPlan(
          (p.ok ? "Ready. " : "Not ready. ") +
            String(p.files_found ?? 0) +
            " file(s). Touches disk: " +
            (p.touches_disk ? "Yes" : "No") +
            (p.error ? ". " + String(p.error) : ""),
        );
      })
      .catch(onError)
      .finally(() => setBusy(false));
  };

  const run = () => {
    setBusy(true);
    invoke("ingest_run", { options: opts })
      .then(() => {
        onStarted();
        onClose();
      })
      .catch(onError)
      .finally(() => setBusy(false));
  };

  const sections = ["Scope & Discovery", "File Touch Policy", "Metadata & Art", "Integrity & Deduplication"];

  return (
    <div className="modal-backdrop" onMouseDown={onClose}>
      <div className="modal ingest" onMouseDown={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <h3>Ingest</h3>
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
        <p>
          A zero-touch pass is the safe starting point. It catalogs your files without changing them.
          You can later add tag edits, repair or organize without importing again.
        </p>
        <div className="tabs">
          <button type="button" className={"tab" + (mode === "basic" ? " active" : "")} onClick={() => setMode("basic")}>
            Basic
          </button>
          <button type="button" className={"tab" + (mode === "advanced" ? " active" : "")} onClick={() => setMode("advanced")}>
            Advanced
          </button>
        </div>

        {mode === "basic" && caps && (
          <div className="preset-grid">
            {caps.presets.map((p) => (
              <button
                key={p.id}
                type="button"
                className={"preset-card" + (opts.preset === p.id ? " on" : "") + (!p.implemented ? " soon" : "")}
                title={p.does + " " + p.does_not}
                onClick={() => p.implemented && setOpts(applyPreset(p.id))}
              >
                <span className="preset-title">
                  {p.label} <Tip cap={p} />
                </span>
                <span className="muted">{p.description}</span>
                <Badge cap={p} />
              </button>
            ))}
          </div>
        )}

        {mode === "advanced" && caps && (
          <div className="ingest-adv">
            {sections.map((section) => (
              <fieldset key={section}>
                <legend>{section}</legend>
                {caps.options
                  .filter((o) => o.section === section)
                  .map((o) => {
                    if (o.kind === "radio" && o.id.startsWith("scope_")) {
                      const value = o.id.replace("scope_", "");
                      return (
                        <label key={o.id} className="opt-row" title={o.does + " " + o.does_not}>
                          <input
                            type="radio"
                            name="scope"
                            checked={opts.scope === value}
                            onChange={() => set({ scope: value })}
                          />
                          {o.label} <Tip cap={o} />
                        </label>
                      );
                    }
                    if (o.kind === "radio" && o.id.startsWith("file_touch_")) {
                      const value = o.id === "file_touch_zero" ? "zero_touch" : o.id.replace("file_touch_", "");
                      return (
                        <label key={o.id} className={"opt-row" + (!o.implemented ? " soon" : "")} title={o.does + " " + o.does_not}>
                          <input
                            type="radio"
                            name="file_touch"
                            checked={opts.file_touch === value}
                            disabled={!o.implemented}
                            onChange={() => o.implemented && set({ file_touch: value })}
                          />
                          {o.label} <Tip cap={o} />
                          {!o.implemented && <span className="muted"> preview only</span>}
                        </label>
                      );
                    }
                    if (o.kind === "radio" && o.id.startsWith("integrity_")) {
                      const value = o.id.replace("integrity_", "");
                      return (
                        <label key={o.id} className="opt-row" title={o.does + " " + o.does_not}>
                          <input
                            type="radio"
                            name="integrity"
                            checked={opts.integrity_depth === value}
                            onChange={() => set({ integrity_depth: value })}
                          />
                          {o.label} <Tip cap={o} />
                        </label>
                      );
                    }
                    const key = o.id as keyof IngestOpts;
                    const checked = Boolean(opts[key]);
                    return (
                      <label key={o.id} className="opt-row" title={o.does + " " + o.does_not}>
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={!o.implemented}
                          onChange={(e) => set({ [key]: e.target.checked } as Partial<IngestOpts>)}
                        />
                        {o.label} <Tip cap={o} />
                      </label>
                    );
                  })}
              </fieldset>
            ))}
          </div>
        )}

        <div className="ingest-target">
          <span>
            Target:{" "}
            {opts.scope === "folder"
              ? opts.paths[0] || "choose a folder"
              : opts.scope === "drive"
                ? opts.paths[0] || "choose a drive"
                : libraryFolders.join(", ") || "no library folder yet"}
          </span>
          {opts.scope === "folder" && (
            <button type="button" onClick={() => void pickFolder()}>
              Choose folder…
            </button>
          )}
          {opts.scope === "drive" && (
            <button type="button" onClick={() => void pickDrive()}>
              Choose drive…
            </button>
          )}
          {byId.get("zero_touch") && <Tip cap={byId.get("zero_touch")!} />}
        </div>
        {plan && <p className="muted">{plan}</p>}
        <div className="ff-buttons">
          <button type="button" onClick={runPlan} disabled={busy}>
            Preview plan
          </button>
          <button type="button" className="primary" onClick={run} disabled={busy || opts.file_touch !== "zero_touch"}>
            Run zero-touch pass
          </button>
        </div>
      </div>
    </div>
  );
}
