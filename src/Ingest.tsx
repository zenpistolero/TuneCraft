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
  fingerprint: boolean;
  fingerprint_lookup: boolean;
}

interface OrganizeOpts {
  mode: string;
  targetRoot: string;
  quarantineRoot: string;
  folderTemplate: string;
  filenameTemplate: string;
  collision: string;
  preserveSidecars: boolean;
  backupJournal: boolean;
  cleanupEmptyDirs: boolean;
  discPrefix: boolean;
  quarantineDuplicates: boolean;
  quarantineUnplayable: boolean;
}

interface PlanOp {
  seq: number;
  opType: string;
  action: string;
  srcPath?: string | null;
  dstPath?: string | null;
  reason?: string | null;
  collisionAction?: string | null;
}

interface OrganizePlan {
  id: string;
  mode: string;
  touchesDisk: boolean;
  ops: PlanOp[];
  counts: {
    moveCount: number;
    copy: number;
    rename: number;
    sidecar: number;
    quarantine: number;
    mkdir: number;
    rmdir: number;
    skip: number;
  };
  warnings: string[];
  example: string;
}

interface PlanRow {
  id: string;
  createdAt: number;
  status: string;
}

interface QuarantineItem {
  id: number;
  originalPath: string;
  quarantinePath: string;
  reason: string;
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
  fingerprint: false,
  fingerprint_lookup: false,
};

const ORG_DEFAULTS: OrganizeOpts = {
  mode: "leave_in_place",
  targetRoot: "",
  quarantineRoot: "",
  folderTemplate: "{album_artist}/{year} - {album}",
  filenameTemplate: "{track2} - {title}.{ext}",
  collision: "skip",
  preserveSidecars: true,
  backupJournal: false,
  cleanupEmptyDirs: false,
  discPrefix: true,
  quarantineDuplicates: false,
  quarantineUnplayable: false,
};

const FOLDER_PRESETS = [
  { label: "Artist / Year - Album", value: "{album_artist}/{year} - {album}" },
  { label: "Artist / Album", value: "{album_artist}/{album}" },
  { label: "Genre / Artist / Album", value: "{genre}/{album_artist}/{album}" },
];

const FILE_PRESETS = [
  { label: "06 - Title.ext", value: "{track2} - {title}.{ext}" },
  { label: "06 Title.ext", value: "{track2} {title}.{ext}" },
  { label: "Artist - Title.ext", value: "{artist} - {title}.{ext}" },
];

function applyPreset(id: string): { opts: IngestOpts; org: OrganizeOpts } {
  const next = { ...DEFAULTS, preset: id };
  const org = { ...ORG_DEFAULTS };
  if (id === "health_audit") {
    next.integrity_depth = "deep";
    next.file_hash = true;
    next.export_reports = true;
  } else if (id === "catalog_online_art") {
    next.online_art = true;
  } else if (id === "copy_organize") {
    next.file_touch = "copy";
    org.mode = "copy_to_managed_folder";
  } else if (id === "organize") {
    next.file_touch = "organize";
    org.mode = "move_into_template";
  } else if (id === "audit_quarantine") {
    next.integrity_depth = "deep";
    next.file_hash = true;
    org.mode = "quarantine";
    org.quarantineDuplicates = true;
    org.quarantineUnplayable = true;
  } else if (id === "fingerprint") {
    next.fingerprint = true;
  }
  return { opts: next, org };
}

function organizeMode(opts: IngestOpts, org: OrganizeOpts): string {
  if (opts.preset === "audit_quarantine" || org.mode === "quarantine") return "quarantine";
  if (opts.file_touch === "copy" || opts.preset === "copy_organize") return "copy_to_managed_folder";
  if (opts.file_touch === "rename") return "rename_in_place";
  if (opts.file_touch === "organize" || opts.preset === "organize") return "move_into_template";
  if (org.quarantineDuplicates || org.quarantineUnplayable) return org.mode === "leave_in_place" ? "leave_in_place" : org.mode;
  return "leave_in_place";
}

function isOrganizeFlow(opts: IngestOpts, org: OrganizeOpts): boolean {
  return organizeMode(opts, org) !== "leave_in_place" || org.quarantineDuplicates || org.quarantineUnplayable;
}

function examplePath(folder: string, file: string): string {
  const fill = (t: string) =>
    t
      .split("{album_artist}").join("Pink Floyd")
      .split("{artist}").join("Pink Floyd")
      .split("{album}").join("The Dark Side of the Moon")
      .split("{year}").join("1973")
      .split("{disc2}").join("01")
      .split("{disc}").join("1")
      .split("{track2}").join("06")
      .split("{track}").join("6")
      .split("{title}").join("Money")
      .split("{ext}").join("flac")
      .split("{genre}").join("Rock");
  return `${fill(folder)}/${fill(file)}`.replace(/\/+/g, "/");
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

function fallbackCap(id: string, label: string, does: string, doesNot: string, disk: boolean): Capability {
  return {
    id,
    label,
    kind: "help",
    default: null,
    description: does,
    does,
    does_not: doesNot,
    touches_disk: disk,
    uses_network: false,
    implemented: true,
  };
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
  const [org, setOrg] = useState<OrganizeOpts>(ORG_DEFAULTS);
  const [planNote, setPlanNote] = useState<string | null>(null);
  const [orgPlan, setOrgPlan] = useState<OrganizePlan | null>(null);
  const [filter, setFilter] = useState("all");
  const [result, setResult] = useState<string | null>(null);
  const [history, setHistory] = useState<PlanRow[]>([]);
  const [quarantine, setQuarantine] = useState<QuarantineItem[]>([]);
  const [fpResults, setFpResults] = useState<Record<string, unknown> | null>(null);
  const [fpReview, setFpReview] = useState<Array<Record<string, unknown>>>([]);
  const [fpPlan, setFpPlan] = useState<Record<string, unknown> | null>(null);
  const [rules, setRules] = useState({
    neverOverwrite: false,
    artistAlbumOnly: false,
    keepTitleCase: true,
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const fail = (e: unknown) => {
    setError(String(e));
    onError(e);
  };

  const refreshHistory = () => {
    invoke<PlanRow[]>("ingest_organize_plans", { limit: 12 }).then(setHistory).catch(() => undefined);
    invoke<QuarantineItem[]>("ingest_quarantine_list").then(setQuarantine).catch(() => undefined);
  };

  useEffect(() => {
    invoke<Caps>("ingest_capabilities").then(setCaps).catch(fail);
    refreshHistory();
  }, [onError]);

  const clearError = () => setError(null);

  const byId = useMemo(() => {
    const m = new Map<string, Capability>();
    caps?.options.forEach((o) => m.set(o.id, o));
    caps?.presets.forEach((o) => m.set(o.id, o));
    return m;
  }, [caps]);

  const set = (patch: Partial<IngestOpts>) => setOpts((o) => ({ ...o, ...patch }));
  const setO = (patch: Partial<OrganizeOpts>) => setOrg((o) => ({ ...o, ...patch }));
  const organizing = isOrganizeFlow(opts, org);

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

  const pickPath = async (key: "targetRoot" | "quarantineRoot") => {
    const picked = await open({ directory: true, multiple: false });
    if (typeof picked === "string") setO({ [key]: picked });
  };

  const organizeRequest = () => ({
    mode: organizeMode(opts, org),
    paths: opts.scope === "folder" || opts.scope === "drive" ? opts.paths : [],
    targetRoot: org.targetRoot || null,
    quarantineRoot: org.quarantineRoot || null,
    folderTemplate: org.folderTemplate,
    filenameTemplate: org.filenameTemplate,
    collision: org.collision,
    preserveSidecars: org.preserveSidecars,
    backupJournal: org.backupJournal,
    cleanupEmptyDirs: org.cleanupEmptyDirs,
    discPrefix: org.discPrefix,
    quarantineDuplicates: org.quarantineDuplicates || organizeMode(opts, org) === "quarantine",
    quarantineUnplayable: org.quarantineUnplayable,
  });

  const runPlan = () => {
    setBusy(true);
    setResult(null);
    clearError();
    if (organizing) {
      invoke<OrganizePlan>("ingest_organize_plan", { options: organizeRequest() })
        .then((p) => {
          setOrgPlan(p);
          setPlanNote(
            `Preview ${p.id.slice(0, 8)}: ${p.ops.length} operation(s). Touches disk: ${p.touchesDisk ? "Yes" : "No"}. Nothing has been written.`,
          );
        })
        .catch(fail)
        .finally(() => setBusy(false));
      return;
    }
    invoke<Record<string, unknown>>("ingest_plan", { options: opts })
      .then((p) => {
        setOrgPlan(null);
        setPlanNote(
          (p.ok ? "Ready. " : "Not ready. ") +
            String(p.files_found ?? 0) +
            " file(s). Touches disk: " +
            (p.touches_disk ? "Yes" : "No") +
            (p.error ? ". " + String(p.error) : ""),
        );
      })
      .catch(fail)
      .finally(() => setBusy(false));
  };

  const run = () => {
    setBusy(true);
    invoke("ingest_run", { options: opts })
      .then(() => {
        onStarted();
        if (!opts.fingerprint) onClose();
        else refreshFingerprint();
      })
      .catch(fail)
      .finally(() => setBusy(false));
  };

  const refreshFingerprint = () => {
    invoke<Record<string, unknown>>("fingerprint_results").then(setFpResults).catch(() => undefined);
    invoke<{ items: Array<Record<string, unknown>> }>("fingerprint_review_list")
      .then((r) => setFpReview(r.items ?? []))
      .catch(() => undefined);
  };

  const runLookup = () => {
    setBusy(true);
    invoke("fingerprint_lookup", {
      options: {
        lookup: true,
        rules: {
          neverOverwriteNonempty: rules.neverOverwrite,
          preferMbArtistAlbumOnly: rules.artistAlbumOnly,
          keepTitleCapitalization: rules.keepTitleCase,
        },
      },
    })
      .then(() => refreshFingerprint())
      .catch(fail)
      .finally(() => setBusy(false));
  };

  const applyPlan = () => {
    if (!orgPlan) return;
    setBusy(true);
    invoke<{ summary: string; errors: string[] }>("ingest_organize_apply", { planId: orgPlan.id, confirm: true })
      .then((r) => {
        setResult(r.summary + (r.errors.length ? " " + r.errors.join("; ") : ""));
        refreshHistory();
      })
      .catch(fail)
      .finally(() => setBusy(false));
  };

  const undoPlan = (id: string) => {
    setBusy(true);
    invoke<{ restored: number; errors: string[] }>("ingest_organize_undo", { planId: id })
      .then((r) => {
        setResult(`Undo restored ${r.restored} operation(s).` + (r.errors.length ? " " + r.errors.join("; ") : ""));
        refreshHistory();
      })
      .catch(fail)
      .finally(() => setBusy(false));
  };

  const restoreItem = (id: number) => {
    setBusy(true);
    invoke("ingest_quarantine_restore", { id, confirm: true })
      .then(() => {
        setResult("Restored quarantined file.");
        refreshHistory();
      })
      .catch(fail)
      .finally(() => setBusy(false));
  };

  const sections = [
    "Scope & Discovery",
    "File Touch Policy",
    "Metadata & Art",
    "Integrity & Deduplication",
    "Organize & Quarantine",
    "Identify & Verify",
  ];

  const visibleOps = (orgPlan?.ops ?? []).filter((op) => {
    if (filter === "all") return true;
    if (filter === "collision") return op.opType === "skip" || !!op.collisionAction;
    if (filter === "sidecar") return op.action === "sidecar" || op.opType === "sidecar";
    return op.opType === filter || op.action === filter;
  });

  const help = (id: string, label: string, does: string, doesNot: string, disk: boolean) =>
    byId.get(id) ?? fallbackCap(id, label, does, doesNot, disk);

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
          Organize, rename, copy and quarantine are a separate preview, then confirm, then undo.
        </p>
        <div className="tabs">
          <button type="button" className={"tab" + (mode === "basic" ? " active" : "")} onClick={() => setMode("basic")} title="Preset cards. Zero-touch catalog is the default and does not write music files.">
            Basic
          </button>
          <HelpTip
            label="Basic ingest"
            does="Shows preset cards. Zero-touch catalog is the default."
            doesNot="Does not write music files until you preview and confirm a write plan."
            touchesDisk={false}
            usesNetwork={false}
          />
          <button type="button" className={"tab" + (mode === "advanced" ? " active" : "")} onClick={() => setMode("advanced")} title="Every ingest option, with disk and network badges.">
            Advanced
          </button>
          <HelpTip
            label="Advanced ingest"
            does="Exposes scope, hashing, integrity, organize, and fingerprint options."
            doesNot="Does not skip the preview-and-confirm step for writes."
            touchesDisk={false}
            usesNetwork={false}
          />
        </div>

        {mode === "basic" && caps && (
          <div className="preset-grid">
            {caps.presets.map((p) => (
              <button
                key={p.id}
                type="button"
                className={"preset-card" + (opts.preset === p.id ? " on" : "") + (!p.implemented ? " soon" : "")}
                title={p.does + " " + p.does_not}
                onClick={() => {
                  if (!p.implemented) return;
                  const next = applyPreset(p.id);
                  setOpts(next.opts);
                  setOrg(next.org);
                  setOrgPlan(null);
                }}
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
                      const value =
                        o.id === "file_touch_zero"
                          ? "zero_touch"
                          : o.id === "file_touch_rename"
                            ? "rename"
                            : o.id.replace("file_touch_", "");
                      return (
                        <label key={o.id} className={"opt-row" + (!o.implemented ? " soon" : "")} title={o.does + " " + o.does_not}>
                          <input
                            type="radio"
                            name="file_touch"
                            checked={opts.file_touch === value}
                            disabled={!o.implemented}
                            onChange={() => {
                              if (!o.implemented) return;
                              set({ file_touch: value, preset: "custom" });
                              if (value === "zero_touch") setO({ mode: "leave_in_place" });
                              if (value === "organize") setO({ mode: "move_into_template" });
                              if (value === "copy") setO({ mode: "copy_to_managed_folder" });
                              if (value === "rename") setO({ mode: "rename_in_place" });
                            }}
                          />
                          {o.label} <Tip cap={o} />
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
                    if (o.kind === "text" || o.kind === "select") {
                      return null;
                    }
                    if (section === "Organize & Quarantine") {
                      const keyMap: Record<string, keyof OrganizeOpts> = {
                        preserve_sidecars: "preserveSidecars",
                        backup_journal: "backupJournal",
                        cleanup_empty_dirs: "cleanupEmptyDirs",
                        quarantine_duplicates: "quarantineDuplicates",
                        quarantine_unplayable: "quarantineUnplayable",
                      };
                      const key = keyMap[o.id];
                      if (!key) return null;
                      return (
                        <label key={o.id} className="opt-row" title={o.does + " " + o.does_not}>
                          <input
                            type="checkbox"
                            checked={Boolean(org[key])}
                            onChange={(e) => setO({ [key]: e.target.checked } as Partial<OrganizeOpts>)}
                          />
                          {o.label} <Tip cap={o} />
                        </label>
                      );
                    }
                    if (section === "Identify & Verify" && !(o.id in opts)) {
                      return (
                        <label key={o.id} className="opt-row" title={o.does + " " + o.does_not}>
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

        {organizing && (
          <div className="organize-box">
            <h4>Organize preview</h4>
            <label className="opt-row">
              Folder template
              <Tip
                cap={help(
                  "folder_template",
                  "Folder template",
                  "Builds destination folders from tags.",
                  "Does not write until you confirm.",
                  true,
                )}
              />
            </label>
            <input
              className="wide"
              value={org.folderTemplate}
              onChange={(e) => setO({ folderTemplate: e.target.value })}
            />
            <div className="preset-row">
              {FOLDER_PRESETS.map((p) => (
                <button key={p.value} type="button" onClick={() => setO({ folderTemplate: p.value })}>
                  {p.label}
                </button>
              ))}
            </div>
            <label className="opt-row">
              Filename template
              <Tip
                cap={help(
                  "filename_template",
                  "Filename template",
                  "Renames the file stem from tags.",
                  "Does not change tags inside the file.",
                  true,
                )}
              />
            </label>
            <input
              className="wide"
              value={org.filenameTemplate}
              onChange={(e) => setO({ filenameTemplate: e.target.value })}
            />
            <div className="preset-row">
              {FILE_PRESETS.map((p) => (
                <button key={p.value} type="button" onClick={() => setO({ filenameTemplate: p.value })}>
                  {p.label}
                </button>
              ))}
            </div>
            <p className="muted">Example: {orgPlan?.example || examplePath(org.folderTemplate, org.filenameTemplate)}</p>
            <label className="opt-row">
              Collision policy
              <Tip
                cap={help(
                  "collision",
                  "Collision policy",
                  "Never overwrites a file.",
                  "Does not silently replace an existing file.",
                  true,
                )}
              />
              <select value={org.collision} onChange={(e) => setO({ collision: e.target.value })}>
                <option value="skip">Skip</option>
                <option value="append_number">Append number (2)</option>
                <option value="quarantine_duplicate">Quarantine duplicate</option>
              </select>
            </label>
            {(organizeMode(opts, org) === "move_into_template" || organizeMode(opts, org) === "copy_to_managed_folder") && (
              <div className="ingest-target">
                <span>Target folder: {org.targetRoot || "choose a folder"}</span>
                <button type="button" onClick={() => void pickPath("targetRoot")}>
                  Choose target…
                </button>
                <HelpTip
                  label="Target folder"
                  does="Organize and copy write into this folder after you confirm."
                  doesNot="Does not change files until Confirm & Apply. Copy leaves originals untouched."
                  touchesDisk={true}
                  usesNetwork={false}
                />
              </div>
            )}
            {(org.quarantineDuplicates || org.quarantineUnplayable || organizeMode(opts, org) === "quarantine" || org.collision === "quarantine_duplicate") && (
              <div className="ingest-target">
                <span>Quarantine folder: {org.quarantineRoot || "choose a folder"}</span>
                <button type="button" onClick={() => void pickPath("quarantineRoot")}>
                  Choose quarantine…
                </button>
                <HelpTip
                  label="Quarantine folder"
                  does="Moves flagged files here and writes a JSON note for each one. Undo or Restore puts them back."
                  doesNot="Never permanently deletes a file."
                  touchesDisk={true}
                  usesNetwork={false}
                />
              </div>
            )}
            {mode === "basic" && (
              <>
                <label className="opt-row">
                  <input
                    type="checkbox"
                    checked={org.preserveSidecars}
                    onChange={(e) => setO({ preserveSidecars: e.target.checked })}
                  />
                  Preserve sidecar files
                  <Tip
                    cap={help(
                      "preserve_sidecars",
                      "Preserve sidecar files",
                      "Carries .lrc, cover.jpg and similar files with the tracks.",
                      "Does not invent sidecars that are not already on disk.",
                      true,
                    )}
                  />
                </label>
                <label className="opt-row">
                  <input
                    type="checkbox"
                    checked={org.backupJournal}
                    onChange={(e) => setO({ backupJournal: e.target.checked })}
                  />
                  Backup journal before mutating
                  <Tip
                    cap={help(
                      "backup_journal",
                      "Backup journal",
                      "Copies or hardlinks each file into the app data folder before a move.",
                      "Does not replace Undo.",
                      true,
                    )}
                  />
                </label>
                <label className="opt-row">
                  <input
                    type="checkbox"
                    checked={org.cleanupEmptyDirs}
                    onChange={(e) => setO({ cleanupEmptyDirs: e.target.checked })}
                  />
                  Remove empty folders after moves
                  <Tip
                    cap={help(
                      "cleanup_empty_dirs",
                      "Empty-folder cleanup",
                      "Removes folders that became empty after a move. Undo recreates them.",
                      "Never deletes a non-empty folder or a library root.",
                      true,
                    )}
                  />
                </label>
              </>
            )}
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
        {planNote && <p className="muted">{planNote}</p>}
        {error && <p className="ingest-error">{error}</p>}
        {result && <p>{result}</p>}

        {orgPlan && (
          <div className="organize-preview">
            <div className="preset-row">
              {["all", "move", "copy", "rename", "sidecar", "quarantine", "collision"].map((f) => (
                <button key={f} type="button" className={filter === f ? "on" : ""} onClick={() => setFilter(f)}>
                  {f}
                </button>
              ))}
            </div>
            <p className="muted">
              Move {orgPlan.counts.moveCount} · Copy {orgPlan.counts.copy} · Rename {orgPlan.counts.rename} · Sidecar{" "}
              {orgPlan.counts.sidecar} · Quarantine {orgPlan.counts.quarantine} · Skip {orgPlan.counts.skip}
            </p>
            <div className="diff-table">
              <div className="diff-head">
                <span>Action</span>
                <span>Before</span>
                <span>After</span>
              </div>
              {visibleOps.map((op) => (
                <div key={op.seq} className="diff-row">
                  <span>{op.action || op.opType}</span>
                  <span title={op.srcPath ?? ""}>{op.srcPath ?? "—"}</span>
                  <span title={op.dstPath ?? ""}>{op.dstPath ?? op.reason ?? "—"}</span>
                </div>
              ))}
            </div>
            {orgPlan.warnings.length > 0 && <p className="muted">{orgPlan.warnings.join(" ")}</p>}
            <div className="ff-buttons">
              <button type="button" className="primary" onClick={applyPlan} disabled={busy} title="Writes the previewed organize plan. Requires this confirmation.">
                Confirm & Apply
              </button>
              <HelpTip
                label="Confirm organize"
                does="Applies the previewed rename, move, copy, or quarantine plan."
                doesNot="Does not run until you click Confirm. Undo reverses an applied plan."
                touchesDisk={true}
                usesNetwork={false}
              />
              <button type="button" onClick={() => undoPlan(orgPlan.id)} disabled={busy} title="Restores paths from the journal. Does not permanently delete files.">
                Undo
              </button>
            </div>
          </div>
        )}

        {(history.length > 0 || quarantine.length > 0) && (
          <div className="organize-history">
            <h4>Recent plans</h4>
            {history.map((p) => (
              <div key={p.id} className="opt-row">
                <span>
                  {p.id.slice(0, 8)} · {p.status}
                </span>
                {(p.status === "applied" || p.status === "partial") && (
                  <button type="button" onClick={() => undoPlan(p.id)} disabled={busy}>
                    Undo
                  </button>
                )}
              </div>
            ))}
            {quarantine.length > 0 && <h4>Quarantine</h4>}
            {quarantine.map((q) => (
              <div key={q.id} className="opt-row">
                <span title={q.originalPath}>
                  {q.reason}: {q.originalPath}
                </span>
                <button type="button" onClick={() => restoreItem(q.id)} disabled={busy}>
                  Restore
                </button>
              </div>
            ))}
          </div>
        )}

        {(opts.fingerprint || opts.preset === "fingerprint") && (
          <div className="organize-box">
            <h4>Identify & verify</h4>
            <p className="muted">
              Fingerprints stay on this computer. AcoustID lookup is opt-in and sends fingerprints, not audio.
            </p>
            <label className="opt-row">
              <input
                type="checkbox"
                checked={opts.fingerprint_lookup}
                onChange={(e) => set({ fingerprint_lookup: e.target.checked })}
              />
              Look up AcoustID after fingerprinting
              {byId.get("fingerprint_lookup") && <Tip cap={byId.get("fingerprint_lookup")!} />}
            </label>
            <label className="opt-row">
              <input
                type="checkbox"
                checked={rules.neverOverwrite}
                onChange={(e) => setRules((r) => ({ ...r, neverOverwrite: e.target.checked }))}
              />
              Never overwrite non-empty fields
              <HelpTip
                label="Never overwrite non-empty fields"
                does="Leaves a field alone when the file already has a value."
                doesNot="Does not write tags by itself."
                touchesDisk={false}
                usesNetwork={false}
              />
            </label>
            <label className="opt-row">
              <input
                type="checkbox"
                checked={rules.artistAlbumOnly}
                onChange={(e) => setRules((r) => ({ ...r, artistAlbumOnly: e.target.checked }))}
              />
              Prefer MusicBrainz for artist / album only
              <HelpTip
                label="Artist / album only"
                does="Only proposes artist and album changes from MusicBrainz."
                doesNot="Does not change title, track or disc numbers."
                touchesDisk={false}
                usesNetwork={false}
              />
            </label>
            <label className="opt-row">
              <input
                type="checkbox"
                checked={rules.keepTitleCase}
                onChange={(e) => setRules((r) => ({ ...r, keepTitleCase: e.target.checked }))}
              />
              Keep my title capitalization
              <HelpTip
                label="Keep title capitalization"
                does="If titles match ignoring case, keeps your spelling."
                doesNot="Does not invent a new title."
                touchesDisk={false}
                usesNetwork={false}
              />
            </label>
            <div className="ff-buttons">
              <button type="button" onClick={runLookup} disabled={busy} title="Sends fingerprints and durations to AcoustID. Needs your keys. Does not send audio.">
                Look up AcoustID
              </button>
              <HelpTip
                label="Look up AcoustID"
                does="Looks up stored fingerprints on AcoustID and MusicBrainz."
                doesNot="Does not send audio. Does not write tags until you confirm a write-back."
                touchesDisk={false}
                usesNetwork={true}
              />
              <button type="button" onClick={refreshFingerprint} disabled={busy} title="Reloads fingerprint matches from the database. Does not use the network.">
                Refresh results
              </button>
              <button
                type="button"
                onClick={() =>
                  invoke("fingerprint_review_accept", { options: { threshold: 0.9 } })
                    .then(refreshFingerprint)
                    .catch(fail)
                }
              >
                Accept all ≥ 0.90
              </button>
              <button
                type="button"
                onClick={() =>
                  invoke<Record<string, unknown>>("fingerprint_plan", { options: { target: "db" } })
                    .then(setFpPlan)
                    .catch(fail)
                }
              >
                Preview DB write-back
              </button>
              <button
                type="button"
                onClick={() =>
                  invoke<Record<string, unknown>>("fingerprint_plan", { options: { target: "tags" } })
                    .then(setFpPlan)
                    .catch(fail)
                }
              >
                Preview tag write-back
              </button>
            </div>
            {fpResults && (
              <p className="muted">
                Fingerprints: {String(fpResults.fingerprints ?? 0)}. Mismatches: {String(fpResults.mismatches ?? 0)}.
                Acoustic duplicate groups: {Array.isArray(fpResults.acousticDuplicates) ? fpResults.acousticDuplicates.length : 0}.
              </p>
            )}
            {Array.isArray(fpResults?.acousticDuplicates) &&
              (fpResults!.acousticDuplicates as Array<Record<string, unknown>>).map((g) => (
                <div key={String(g.key)} className="opt-row">
                  <span>
                    Keep {String(g.keep)}; extras {(g.extras as string[] | undefined)?.length ?? 0}
                  </span>
                </div>
              ))}
            {fpReview.map((row) => (
              <div key={String(row.id)} className="opt-row">
                <span>
                  {String(row.path)} · {String(row.field)}: {String(row.currentValue ?? "")} → {String(row.proposedValue ?? "")}{" "}
                  ({String(row.status)})
                </span>
                {row.status === "pending" && (
                  <>
                    <button
                      type="button"
                      onClick={() =>
                        invoke("fingerprint_review_accept", { options: { id: row.id } })
                          .then(refreshFingerprint)
                          .catch(fail)
                      }
                    >
                      Accept
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        invoke("fingerprint_review_reject", { options: { id: row.id } })
                          .then(refreshFingerprint)
                          .catch(fail)
                      }
                    >
                      Reject
                    </button>
                  </>
                )}
              </div>
            ))}
            {Array.isArray(fpResults?.artOffers) &&
              (fpResults!.artOffers as Array<Record<string, unknown>>).map((o) => (
                <div key={String(o.path)} className="opt-row">
                  <span>
                    Low-res art {String(o.width ?? "?")}×{String(o.height ?? "?")} · {String(o.path)}
                  </span>
                  {Boolean(o.available) && (
                    <button
                      type="button"
                      onClick={() =>
                        invoke<Record<string, unknown>>("fingerprint_art_plan", { options: { path: o.path } })
                          .then(setFpPlan)
                          .catch(fail)
                      }
                    >
                      Preview upgrade
                    </button>
                  )}
                </div>
              ))}
            {fpPlan && (
              <div>
                <p>Write-back preview {String(fpPlan.id ?? fpPlan.planId ?? "").toString().slice(0, 8)}. Nothing written yet.</p>
                <button
                  type="button"
                  className="primary"
                  onClick={() => {
                    const tagPlan = fpPlan.tagPlan as { id?: string } | undefined;
                    const id = String(fpPlan.id ?? tagPlan?.id ?? "");
                    const art = Boolean(tagPlan && !fpPlan.target);
                    const cmd = art ? "fingerprint_art_apply" : "fingerprint_apply";
                    invoke(cmd, { options: { planId: art ? tagPlan?.id : id, confirm: true } })
                      .then(() => {
                        setResult("Write-back applied.");
                        refreshFingerprint();
                      })
                      .catch(fail);
                  }}
                >
                  Confirm & Apply
                </button>
                <button
                  type="button"
                  onClick={() =>
                    invoke("fingerprint_undo", { options: { planId: fpPlan.id } }).then(() => setResult("Undone.")).catch(fail)
                  }
                >
                  Undo
                </button>
              </div>
            )}
          </div>
        )}

        <div className="ff-buttons ingest-actions">
          <button type="button" onClick={runPlan} disabled={busy} title="Dry-run: counts files and shows what would happen. Does not write music files.">
            Preview plan
          </button>
          <HelpTip
            label="Preview plan"
            does="Validates the chosen ingest or organize options and shows a dry run."
            doesNot="Does not write music files."
            touchesDisk={false}
            usesNetwork={false}
          />
          {!organizing && (
            <button
              type="button"
              className="primary"
              onClick={run}
              disabled={busy || opts.file_touch !== "zero_touch"}
              title="Catalogs files into the database. Opens music files for reading only."
            >
              Run zero-touch pass
            </button>
          )}
          {!organizing && (
            <HelpTip
              label="Zero-touch pass"
              does="Reads tags and fills the library database."
              doesNot="Does not write tags, rename files, or use the network."
              touchesDisk={false}
              usesNetwork={false}
            />
          )}
        </div>
      </div>
    </div>
  );
}
