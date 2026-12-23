import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { ProgressLine, mb, useFfmpeg } from "./ffmpeg";
import type { LibraryRoot, RelinkLogRow, Settings } from "./types";
import { applyTheme, normalizeTheme, type Theme } from "./theme";

/** The Settings window. It will grow more tabs (see ROADMAP.md). */
export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const [tab, setTab] = useState<"formats" | "library" | "playback" | "appearance">("formats");
  const { status, progress, error, setError, refresh, install } = useFfmpeg();
  const act = (cmd: string, args?: Record<string, unknown>) =>
    invoke(cmd, args).then(() => setError(null)).catch((e) => setError(String(e))).finally(refresh);
  const choose = async () => {
    const file = await open({ multiple: false, title: "Choose the ffmpeg program" });
    if (typeof file === "string") act("ffmpeg_use", { source: "custom", customPath: file });
  };
  const busy = progress !== null || status?.installing;

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal settings" role="dialog" aria-label="Settings" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <h2>Settings</h2>
          <button onClick={onClose}>Close</button>
        </div>
        <div className="tabs">
          <button className={"tab" + (tab === "formats" ? " active" : "")} onClick={() => setTab("formats")}>
            Extra formats
          </button>
          <button className={"tab" + (tab === "library" ? " active" : "")} onClick={() => setTab("library")}>
            Library
          </button>
          <button className={"tab" + (tab === "playback" ? " active" : "")} onClick={() => setTab("playback")}>
            Playback
          </button>
          <button className={"tab" + (tab === "appearance" ? " active" : "")} onClick={() => setTab("appearance")}>
            Appearance
          </button>
        </div>
        {tab === "library" ? (
          <LibraryTab />
        ) : tab === "playback" ? (
          <PlaybackTab />
        ) : tab === "appearance" ? (
          <AppearanceTab />
        ) : (
        <section>
          <h3>Extra formats (FFmpeg)</h3>
          <p className="muted">
            TuneCraft plays MP3, AAC/M4A, FLAC, Ogg Vorbis, WAV and ALAC itself. Windows Media Audio (WMA, including WMA Lossless)
            and other formats need the free FFmpeg program. FFmpeg is not part of TuneCraft: it is downloaded from its publisher
            on request, checked against a known checksum and kept in TuneCraft's own data folder. It runs as a separate program
            and is only used for files TuneCraft cannot play itself.
          </p>
          {!status ? (
            <p>Loading…</p>
          ) : (
            <>
              <p>
                <strong>{status.enabled ? "On" : "Off"}</strong>
                {status.enabled && status.version && " — FFmpeg " + status.version}
                {status.enabled && status.source && " (" + { managed: "downloaded by TuneCraft", system: "found on the PATH", custom: "chosen file" }[status.source] + ")"}
              </p>
              {status.path && status.enabled && <p className="muted path">{status.path}</p>}
              {status.problem && <p className="error">{status.problem}</p>}
              {progress && <ProgressLine progress={progress} />}
              {error && <p className="error">{error}</p>}
              <div className="ff-buttons">
                {status.download ? (
                  <button disabled={busy || status.source === "managed" && status.managedInstalled} onClick={install}>
                    Enable extra formats (FFmpeg)
                  </button>
                ) : (
                  <span className="muted">No download is listed for this computer ({status.platform}); use your own FFmpeg below.</span>
                )}
                {busy && <button onClick={() => invoke("ffmpeg_cancel")}>Cancel</button>}
                {status.managedInstalled && (
                  <button disabled={busy} onClick={() => act("ffmpeg_remove")}>Remove downloaded FFmpeg</button>
                )}
                {status.enabled && status.source !== "managed" && (
                  <button onClick={() => act("ffmpeg_use", { source: null, customPath: null })}>Turn off</button>
                )}
              </div>
              {status.download && (
                <p className="muted">
                  Download: FFmpeg {status.download.version} from {status.download.host}, about {mb(status.download.sizeBytes)} (about 2x
                  that on disk). Installed: {status.managedInstalled ? "yes (FFmpeg " + status.managedVersion + ")" : "no"}.
                </p>
              )}
              <h4>Or use an FFmpeg you already have</h4>
              <div className="ff-buttons">
                <button
                  disabled={!status.systemPath || (status.enabled && status.source === "system")}
                  onClick={() => act("ffmpeg_use", { source: "system", customPath: null })}
                  title={status.systemPath ?? "No ffmpeg was found on the PATH"}
                >
                  Use FFmpeg from the PATH
                </button>
                <button onClick={choose}>Choose ffmpeg file…</button>
                {status.managedInstalled && status.source !== "managed" && (
                  <button onClick={() => act("ffmpeg_use", { source: "managed", customPath: null })}>Use the downloaded FFmpeg</button>
                )}
              </div>
              <p className="muted">
                {status.systemPath ? "Found on the PATH: " + status.systemPath : "No ffmpeg found on the PATH."}
                {status.customPath && " Chosen file: " + status.customPath}
              </p>
              <label className="check">
                <input
                  type="checkbox"
                  checked={status.dontAsk}
                  onChange={(e) => act("ffmpeg_dont_ask", { value: e.target.checked })}
                />
                Don't offer to enable FFmpeg when I play a file that needs it
              </label>
            </>
          )}
        </section>
        )}
      </div>
    </div>
  );
}

/** Theme and session restore. */
function AppearanceTab() {
  const [theme, setTheme] = useState<Theme>("system");
  const [restore, setRestore] = useState(true);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    invoke<Settings>("get_settings")
      .then((s) => {
        setTheme(normalizeTheme(s.theme));
        setRestore(s.restoreSession !== false);
      })
      .catch((e) => setError(String(e)));
  }, []);
  const saveTheme = (next: Theme) => {
    setTheme(next);
    applyTheme(next);
    invoke("set_theme", { theme: next })
      .then(() => setError(null))
      .catch((e) => setError(String(e)));
  };
  const saveRestore = (on: boolean) => {
    setRestore(on);
    invoke("set_restore_session", { enabled: on })
      .then(() => setError(null))
      .catch((e) => setError(String(e)));
  };
  return (
    <section>
      <h3>Theme</h3>
      <p className="muted">Light, dark, or follow the operating system. The choice is remembered.</p>
      <label>
        Theme{" "}
        <select className="theme-select" value={theme} onChange={(e) => saveTheme(normalizeTheme(e.target.value))}>
          <option value="system">System</option>
          <option value="light">Light</option>
          <option value="dark">Dark</option>
        </select>
      </label>
      <h3>Session</h3>
      <p className="muted">
        When this is on, TuneCraft restores the window, the last view, and the last queue paused. Playback never
        starts on its own.
      </p>
      <label className="check">
        <input type="checkbox" checked={restore} onChange={(e) => saveRestore(e.target.checked)} />
        Restore session on launch
      </label>
      {error && <p className="error">{error}</p>}
    </section>
  );
}

/** ReplayGain mode and pre-amp. */
function PlaybackTab() {
  const [mode, setMode] = useState("off");
  const [preamp, setPreamp] = useState(0);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    invoke<{ replaygain?: string; replaygainPreamp?: number }>("get_settings")
      .then((s) => {
        setMode(s.replaygain || "off");
        setPreamp(s.replaygainPreamp ?? 0);
      })
      .catch((e) => setError(String(e)));
  }, []);
  const save = (nextMode: string, nextPre: number) => {
    setMode(nextMode);
    setPreamp(nextPre);
    invoke("set_replaygain", { mode: nextMode, preamp: nextPre })
      .then(() => setError(null))
      .catch((e) => setError(String(e)));
  };
  return (
    <section>
      <h3>ReplayGain</h3>
      <p className="muted">
        ReplayGain evens out loudness using tags already in the files. Track uses each song's own gain; Album keeps
        an album's relative loudness. Peak tags prevent clipping. Music files are never written.
      </p>
      <label>
        Mode{" "}
        <select value={mode} onChange={(e) => save(e.target.value, preamp)}>
          <option value="off">Off</option>
          <option value="track">Track</option>
          <option value="album">Album</option>
        </select>
      </label>
      <label className="check">
        Pre-amp {preamp.toFixed(1)} dB
        <input
          type="range"
          min={-15}
          max={15}
          step={0.5}
          value={preamp}
          onChange={(e) => save(mode, Number(e.target.value))}
        />
      </label>
      {error && <p className="error">{error}</p>}
    </section>
  );
}

/** Missing-file history and the log of files matched after a move or copy. */
function LibraryTab() {
  const [orphans, setOrphans] = useState<number | null>(null);
  const [log, setLog] = useState<RelinkLogRow[] | null>(null);
  const [days, setDays] = useState(30);
  const [confirming, setConfirming] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = () => {
    invoke<number>("orphan_count").then(setOrphans).catch((e) => setError(String(e)));
    invoke<RelinkLogRow[]>("relink_log", { limit: 100 }).then(setLog).catch((e) => setError(String(e)));
  };
  useEffect(load, []);

  const forget = () => {
    setConfirming(false);
    invoke<number>("purge_orphans", { olderThanDays: days })
      .then((n) => {
        setNote("Forgot " + n + (n === 1 ? " missing file." : " missing files."));
        setError(null);
        load();
      })
      .catch((e) => setError(String(e)));
  };

  const [roots, setRoots] = useState<LibraryRoot[]>([]);
  const loadRoots = () => invoke<LibraryRoot[]>("library_roots").then(setRoots).catch((e) => setError(String(e)));
  useEffect(() => {
    loadRoots();
  }, []);
  const addFolder = async () => {
    const picked = await open({ directory: true, multiple: false });
    if (typeof picked !== "string") return;
    invoke<LibraryRoot[]>("add_library_folder", { folder: picked }).then(setRoots).catch((e) => setError(String(e)));
  };
  const removeFolder = (path: string) => {
    invoke<LibraryRoot[]>("remove_library_folder", { folder: path }).then(setRoots).catch((e) => setError(String(e)));
  };

  return (
    <section>
      <h3>Library folders</h3>
      <p className="muted">
        TuneCraft scans and watches every folder listed here. An unplugged drive is marked offline: its songs stay in
        the library and are not treated as missing.
      </p>
      {roots.length === 0 && <p className="muted">No folders yet.</p>}
      <ul className="relink">
        {roots.map((r) => (
          <li key={r.path}>
            <div className="path">{r.path}</div>
            <div className="ff-buttons">
              <span className={r.online ? "watching" : "warn"}>{r.online ? "online" : "offline"}</span>
              <button type="button" onClick={() => removeFolder(r.path)}>Remove</button>
            </div>
          </li>
        ))}
      </ul>
      <div className="ff-buttons">
        <button type="button" onClick={addFolder}>Add folder…</button>
      </div>

      <h3>Missing files</h3>
      <p className="muted">
        When a file disappears, TuneCraft keeps its rating, play count, favorite mark and custom fields, in case it
        comes back under a new name. Forgetting a missing file drops that history. Playlist rows for it stay, but they
        show as missing. This cannot be undone.
      </p>
      <p>{orphans === null ? "Loading…" : orphans + (orphans === 1 ? " missing file is remembered." : " missing files are remembered.")}</p>
      <label>
        Missing for at least{" "}
        <input
          className="days"
          type="number"
          min={0}
          value={days}
          onChange={(e) => {
            setDays(Math.max(0, Number(e.target.value) || 0));
            setConfirming(false);
          }}
        />{" "}
        days (0 means all of them)
      </label>
      {confirming ? (
        <div className="ff-buttons">
          <span>Forget the history of files missing for at least {days === 0 ? "any time" : days + " days"}?</span>
          <button className="primary" onClick={forget}>Forget them</button>
          <button onClick={() => setConfirming(false)}>Cancel</button>
        </div>
      ) : (
        <div className="ff-buttons">
          <button onClick={() => setConfirming(true)} disabled={!orphans}>Forget missing files…</button>
        </div>
      )}
      {note && <p>{note}</p>}
      {error && <p className="error">{error}</p>}

      <h3>Matched moves and copies</h3>
      <p className="muted">
        When a file is renamed, moved, or copied, TuneCraft can carry its rating and play counts to the new file.
        The newest matches are listed here.
      </p>
      {log === null && <p>Loading…</p>}
      {log?.length === 0 && <p className="muted">No matches yet.</p>}
      {log && log.length > 0 && (
        <ul className="relink">
          {log.map((row) => (
            <li key={row.id}>
              <div>
                <strong>{row.kind === "copied" ? "Copied" : "Moved or renamed"}</strong>
                <span className="muted"> {new Date(row.at).toLocaleString()}</span>
              </div>
              <div className="path muted" title={row.hash}>{row.fromPath}</div>
              <div className="path">→ {row.toPath}</div>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
