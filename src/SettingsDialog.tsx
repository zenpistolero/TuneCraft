import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { ProgressLine, mb, useFfmpeg } from "./ffmpeg";
import { HelpTip, helpTitle } from "./HelpTip";
import type { LibraryRoot, RelinkLogRow, Settings } from "./types";
import { applyTheme, normalizeTheme, type Theme } from "./theme";

/** The Settings window. It will grow more tabs (see ROADMAP.md). */
export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const [tab, setTab] = useState<"formats" | "library" | "playback" | "appearance" | "suno" | "acoustid" | "media">("formats");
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
          <button className={"tab" + (tab === "suno" ? " active" : "")} onClick={() => setTab("suno")}>
            Suno
          </button>
          <button className={"tab" + (tab === "acoustid" ? " active" : "")} onClick={() => setTab("acoustid")}>
            AcoustID
          </button>
          <button className={"tab" + (tab === "media" ? " active" : "")} onClick={() => setTab("media")}>
            Media Server
          </button>
        </div>
        {tab === "library" ? (
          <LibraryTab />
        ) : tab === "playback" ? (
          <PlaybackTab />
        ) : tab === "appearance" ? (
          <AppearanceTab />
        ) : tab === "suno" ? (
          <SunoTab />
        ) : tab === "acoustid" ? (
          <AcoustidTab />
        ) : tab === "media" ? (
          <MediaServerTab />
        ) : (
        <section>
          <h3>Extra formats (FFmpeg) <HelpTip id="ffmpeg" /></h3>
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
                  <button disabled={busy || status.source === "managed" && status.managedInstalled} onClick={install} title={helpTitle("ffmpeg")}>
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
      <h3>Theme <HelpTip id="theme" /></h3>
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
      <HelpTip id="restoreSession" />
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
      <h3>ReplayGain <HelpTip id="replaygain" /></h3>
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
      <h3>Library folders <HelpTip id="addFolder" /></h3>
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
          <button onClick={() => setConfirming(true)} disabled={!orphans} title={helpTitle("forgetMissing")}>Forget missing files…</button>
          <HelpTip id="forgetMissing" />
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

function SunoTab() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [status, setStatus] = useState<{ connected?: boolean; kind?: string; clipCount?: number; libraryNeedsSignIn?: boolean } | null>(null);
  const [token, setToken] = useState("");
  const [error, setError] = useState<string | null>(null);
  const refresh = () => {
    invoke<Settings>("get_settings").then(setSettings).catch((e) => setError(String(e)));
    invoke<typeof status>("suno_status").then(setStatus).catch((e) => setError(String(e)));
  };
  useEffect(refresh, []);
  const save = (patch: Record<string, unknown>) =>
    invoke<Settings>("suno_settings", patch).then(setSettings).catch((e) => setError(String(e)));
  if (!settings) return <p>Loading…</p>;
  return (
    <section>
      <h3>Suno</h3>
      <p className="muted">
        Every generation you own is imported as a streamable cloud track. Nothing is written to disk until you download.
        TuneCraft cannot delete or trash songs on suno.com (the API has no delete). Hide is TuneCraft-only.
      </p>
      <p>
        {status?.connected ? `Connected (${status.kind || "token"}), ${status.clipCount ?? 0} clips` : "Not connected"}
        {status?.libraryNeedsSignIn ? " — an API key may not list the full library; sign in with Suno for library:read." : ""}
      </p>
      <label className="opt-row">
        Token or API key
        <input type="password" value={token} onChange={(e) => setToken(e.target.value)} autoComplete="off" />
        <HelpTip
          label="Connect Suno"
          does="Stores your API key or suno.com sign-in token locally (app data, not the music folder) and uses it to read your library."
          doesNot="Never deletes or changes anything on suno.com. Never logs the token. An API key may get 403 on library listing; a suno.com sign-in with library:read unlocks My Songs."
          touchesDisk={true}
          usesNetwork={true}
        />
      </label>
      <div className="ff-buttons">
        <button type="button" onClick={() => invoke("suno_connect", { token, kind: token.startsWith("sk_") ? "api_key" : "oauth" }).then(refresh).catch((e) => setError(String(e)))}>
          Connect
        </button>
        <button
          type="button"
          onClick={() =>
            invoke<{ authorizeUrl: string }>("suno_connect", { oauth: true })
              .then((v) => {
                window.open(v.authorizeUrl, "_blank");
                return invoke("suno_connect", { finishOauth: true });
              })
              .then(refresh)
              .catch((e) => setError(String(e)))
          }
        >
          Sign in with Suno
        </button>
        <button type="button" onClick={() => invoke("suno_disconnect").then(refresh).catch((e) => setError(String(e)))}>
          Disconnect
        </button>
        <button type="button" onClick={() => invoke("suno_sync", { includeLiked: settings.sunoIncludeLiked }).then(refresh).catch((e) => setError(String(e)))}>
          Sync now
        </button>
      </div>
      <label className="opt-row">
        Sync interval (minutes, 0 = manual / on start)
        <input
          type="number"
          min={0}
          value={settings.sunoSyncIntervalMin ?? 0}
          onChange={(e) => save({ intervalMin: Number(e.target.value) || 0 })}
        />
        <HelpTip label="Sync interval" does="Re-reads new and changed clips on this interval." doesNot="Never writes music files and never spends generation credits." touchesDisk={true} usesNetwork={true} />
      </label>
      <label className="opt-row">
        <input type="checkbox" checked={!!settings.sunoIncludeLiked} onChange={(e) => save({ includeLiked: e.target.checked })} />
        Include liked songs by others (not owned)
        <HelpTip label="Liked songs" does="Also imports songs you liked that other people made, marked not-owned." doesNot="Does not change likes on suno.com." touchesDisk={true} usesNetwork={true} />
      </label>
      <label className="opt-row">
        Download folder
        <input
          value={settings.sunoDownloadFolder ?? ""}
          onChange={(e) => save({ downloadFolder: e.target.value })}
        />
        <button
          type="button"
          onClick={async () => {
            const dir = await open({ directory: true, title: "Suno download folder" });
            if (typeof dir === "string") save({ downloadFolder: dir });
          }}
        >
          Choose…
        </button>
        <HelpTip label="Download folder" does="Optional downloads are planned into this folder with the organizer filename template." doesNot="Connecting Suno never writes here. Downloads need preview and confirm." touchesDisk={true} usesNetwork={true} />
      </label>
      <label className="opt-row">
        Default format
        <select value={settings.sunoDownloadFormat ?? "mp3"} onChange={(e) => save({ downloadFormat: e.target.value })}>
          <option value="mp3">MP3</option>
          <option value="wav">WAV</option>
        </select>
        <HelpTip label="Download format" does="Chooses MP3 or WAV for optional downloads." doesNot="Streaming still uses Suno's stream endpoint and does not download into the music folder." touchesDisk={false} usesNetwork={false} />
      </label>
      <label className="opt-row">
        Artist name on downloads
        <input value={settings.sunoArtistName ?? ""} onChange={(e) => save({ artistName: e.target.value })} />
        <HelpTip label="Artist name" does="Written as the artist tag on downloaded files. Empty uses your Suno handle." doesNot="Does not change the song on suno.com." touchesDisk={false} usesNetwork={false} />
      </label>
      <label className="opt-row">
        <input type="checkbox" checked={!!settings.autoHideOneStar} onChange={(e) => save({ autoHideOneStar: e.target.checked })} />
        Auto-hide songs rated 1 star
        <HelpTip
          label="Auto-hide 1 star"
          does="When on, rating a song 1 star also hides it in TuneCraft. Hidden songs stay searchable with hidden:true."
          doesNot="Does not change the rating scale (0 is still unrated) and does not hide or delete anything on suno.com."
          touchesDisk={false}
          usesNetwork={false}
        />
      </label>
      {error && <p className="error">{error}</p>}
    </section>
  );
}

function AcoustidTab() {
  const [status, setStatus] = useState<{ connected?: boolean; hasUserKey?: boolean } | null>(null);
  const [clientKey, setClientKey] = useState("");
  const [userKey, setUserKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const refresh = () =>
    invoke<{ connected?: boolean; hasUserKey?: boolean }>("acoustid_status")
      .then(setStatus)
      .catch((e) => setError(String(e)));
  useEffect(() => {
    refresh();
  }, []);
  return (
    <section>
      <h3>AcoustID</h3>
      <p className="muted">
        Fingerprint lookups need your own AcoustID application API key. Get one at{" "}
        <a href="https://acoustid.org/new-application" target="_blank" rel="noreferrer">
          acoustid.org/new-application
        </a>
        . From 2027, lookups also need a user key from{" "}
        <a href="https://acoustid.org/api-key" target="_blank" rel="noreferrer">
          acoustid.org/api-key
        </a>
        . Keys are stored locally like Suno credentials and are never logged.
      </p>
      <p>
        Status: <strong>{status?.connected ? "key saved" : "no key"}</strong>
        {status?.hasUserKey ? " · user key saved" : ""}
      </p>
      <label className="opt-row">
        Application API key
        <input type="password" value={clientKey} onChange={(e) => setClientKey(e.target.value)} autoComplete="off" />
        <HelpTip
          label="AcoustID application key"
          does="Identifies TuneCraft to acoustid.org. Stored in the app data folder, not the music folder."
          doesNot="Never written into the repo. Never logged. Lookups send fingerprints, not audio."
          touchesDisk={true}
          usesNetwork={true}
        />
      </label>
      <label className="opt-row">
        User API key (optional until 2027)
        <input type="password" value={userKey} onChange={(e) => setUserKey(e.target.value)} autoComplete="off" />
        <HelpTip
          label="AcoustID user key"
          does="Attributes lookups to your AcoustID account. Required for lookups from 1 January 2027."
          doesNot="Does not submit fingerprints. Never logged."
          touchesDisk={true}
          usesNetwork={true}
        />
      </label>
      <div className="ff-buttons">
        <button
          type="button"
          onClick={() =>
            invoke("acoustid_connect", { clientKey, userKey })
              .then(() => {
                setClientKey("");
                setUserKey("");
                setError(null);
                return refresh();
              })
              .catch((e) => setError(String(e)))
          }
        >
          Save key
        </button>
        <button
          type="button"
          onClick={() => invoke("acoustid_disconnect").then(refresh).catch((e) => setError(String(e)))}
        >
          Remove key
        </button>
      </div>
      {error && <p className="error">{error}</p>}
    </section>
  );
}

type MediaStatus = {
  enabled?: boolean;
  running?: boolean;
  url?: string;
  qrSvg?: string | null;
  error?: string | null;
  lanOnly?: boolean;
  allowOutsideWarning?: string;
  users?: { username: string; hasApiKey: boolean }[];
  clients?: { ip: string; path: string }[];
  adapters?: { id: string; name: string; running: boolean; discovery: string; error?: string | null }[];
  interfaces?: { name: string; ip: string }[];
  config?: {
    enabled: boolean;
    dlna: boolean;
    subsonic: boolean;
    friendlyName: string;
    port: number;
    interface: string;
    includeHidden: boolean;
    includeSuno: boolean;
    allowOutside: boolean;
  };
};

function MediaServerTab() {
  const [st, setSt] = useState<MediaStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [user, setUser] = useState("phone");
  const [pass, setPass] = useState("");
  const refresh = () =>
    invoke<MediaStatus>("media_server_info")
      .then((v) => {
        setSt(v);
        setError(null);
      })
      .catch((e) => setError(String(e)));
  useEffect(() => {
    refresh();
    const id = window.setInterval(refresh, 4000);
    return () => window.clearInterval(id);
  }, []);
  const cfg = st?.config;
  const save = (patch: Record<string, unknown>) =>
    invoke<MediaStatus>("media_server_set", { config: patch })
      .then((v) => {
        setSt(v);
        setError(null);
      })
      .catch((e) => setError(String(e)));
  if (!st || !cfg) return <section>{error ? <p className="error">{error}</p> : <p>Loading…</p>}</section>;
  return (
    <section>
      <h3>Media Server</h3>
      <p className="muted">
        Serves this library on your home Wi-Fi so TVs, receivers and phone apps can play it. Off by default. Read-only.
        Never shares your Suno login. The local /v1 control API stays on this computer.
      </p>
      <label className="opt-row">
        <input type="checkbox" checked={cfg.enabled} onChange={(e) => save({ enabled: e.target.checked })} />
        Enable media server
        <HelpTip
          label="Media server"
          does="Starts the LAN media server so other devices can browse and play the library."
          doesNot="Does not open the /v1 control API to the network and does not write music files."
          touchesDisk={false}
          usesNetwork={true}
          networkNote="Visible to devices on your Wi-Fi. Read-only. Never shares your Suno login."
        />
      </label>
      <label className="opt-row">
        <input type="checkbox" checked={cfg.dlna} onChange={(e) => save({ dlna: e.target.checked })} />
        DLNA / UPnP AV
        <HelpTip
          label="DLNA"
          does="Announces TuneCraft as a UPnP MediaServer so TVs, VLC, Kodi and BubbleUPnP can browse Artists, Albums, Playlists and Suno."
          doesNot="Does not transcode and does not accept library edits from the TV."
          touchesDisk={false}
          usesNetwork={true}
          networkNote="SSDP discovery on your Wi-Fi. Read-only."
        />
      </label>
      <label className="opt-row">
        <input type="checkbox" checked={cfg.subsonic} onChange={(e) => save({ subsonic: e.target.checked })} />
        OpenSubsonic
        <HelpTip
          label="OpenSubsonic"
          does="Serves the Subsonic REST API at /rest for Symfonium, DSub, play:Sub, Feishin and Supersonic."
          doesNot="Does not expose passwords in status replies. Star, rating and scrobble update TuneCraft user data only."
          touchesDisk={false}
          usesNetwork={true}
          networkNote="Phone apps on your Wi-Fi. Needs a username and password."
        />
      </label>
      <label className="opt-row">
        Server name
        <input value={cfg.friendlyName} onChange={(e) => save({ friendlyName: e.target.value })} />
        <HelpTip
          label="Server name"
          does="The name TVs and apps show for this library."
          doesNot="Does not change the computer hostname."
          touchesDisk={false}
          usesNetwork={true}
          networkNote="Visible to devices on your Wi-Fi."
        />
      </label>
      <label className="opt-row">
        Port
        <input type="number" min={0} value={cfg.port} onChange={(e) => save({ port: Number(e.target.value) || 0 })} />
        <HelpTip
          label="Port"
          does="HTTP port for DLNA descriptions, streams and OpenSubsonic. 0 means 8200."
          doesNot="Does not change the Agent control port (7766)."
          touchesDisk={false}
          usesNetwork={true}
          networkNote="Opens this port on the chosen LAN interface."
        />
      </label>
      <label className="opt-row">
        Interface
        <select value={cfg.interface} onChange={(e) => save({ interface: e.target.value })}>
          <option value="">Every private LAN address</option>
          {(st.interfaces ?? []).map((i) => (
            <option key={i.ip} value={i.ip}>
              {i.name} ({i.ip})
            </option>
          ))}
        </select>
        <HelpTip
          label="Interface"
          does="Limits the server to one address, or binds every private LAN address."
          doesNot="Does not bind a public internet address unless Allow outside is on."
          touchesDisk={false}
          usesNetwork={true}
          networkNote="LAN only by default."
        />
      </label>
      <label className="opt-row">
        <input type="checkbox" checked={cfg.includeHidden} onChange={(e) => save({ includeHidden: e.target.checked })} />
        Include hidden tracks
        <HelpTip
          label="Hidden tracks"
          does="Shows tracks marked Hidden to media-server clients."
          doesNot="Does not unhide them in the TuneCraft window."
          touchesDisk={false}
          usesNetwork={true}
          networkNote="Hidden tracks stay off the network unless this is on."
        />
      </label>
      <label className="opt-row">
        <input type="checkbox" checked={cfg.includeSuno} onChange={(e) => save({ includeSuno: e.target.checked })} />
        Include Suno tracks
        <HelpTip
          label="Suno tracks"
          does="Lets TVs and apps play your Suno cloud tracks. A downloaded local copy is used when it exists."
          doesNot="Never sends your Suno login or Suno URLs to the client."
          touchesDisk={false}
          usesNetwork={true}
          networkNote="The server fetches from Suno with your stored login; clients only see TuneCraft URLs."
        />
      </label>
      <label className="opt-row">
        <input
          type="checkbox"
          checked={cfg.allowOutside}
          onChange={(e) => {
            if (e.target.checked && !window.confirm(st.allowOutsideWarning || "Allow addresses outside your network?")) return;
            save({ allowOutside: e.target.checked });
          }}
        />
        Allow outside my network
        <HelpTip
          label="Outside network"
          does="Accepts clients whose address is not a private LAN address."
          doesNot="Does not add encryption or a public hostname. Leave this off on home Wi-Fi."
          touchesDisk={false}
          usesNetwork={true}
          networkNote="Warning: the library can be reached from outside your LAN. Off by default."
        />
      </label>
      {cfg.allowOutside && <p className="error">{st.allowOutsideWarning}</p>}
      <h3>Subsonic users</h3>
      <p className="muted">
        At least one user is required. Passwords are stored like Suno credentials (local file, owner-only) and never logged.
      </p>
      <ul>
        {(st.users ?? []).map((u) => (
          <li key={u.username}>
            {u.username}{" "}
            <button
              type="button"
              onClick={() =>
                invoke("media_server_user_remove", { username: u.username })
                  .then(refresh)
                  .catch((e) => setError(String(e)))
              }
            >
              Remove
            </button>
          </li>
        ))}
      </ul>
      <label className="opt-row">
        Username
        <input value={user} onChange={(e) => setUser(e.target.value)} />
        Password
        <input type="password" value={pass} onChange={(e) => setPass(e.target.value)} />
        <button
          type="button"
          onClick={() =>
            invoke("media_server_user_set", { username: user, password: pass })
              .then(() => {
                setPass("");
                return refresh();
              })
              .catch((e) => setError(String(e)))
          }
        >
          Save user
        </button>
        <HelpTip
          label="Subsonic user"
          does="Adds or updates an OpenSubsonic login used by phone apps."
          doesNot="Does not create a computer account and never shows the password again."
          touchesDisk={true}
          usesNetwork={false}
          networkNote="The password stays on this computer."
        />
      </label>
      <h3>Status</h3>
      <p>
        <strong>{st.running ? "Running" : "Stopped"}</strong>
        {st.url && <> — {st.url}</>}
      </p>
      {st.error && <p className="error">{st.error}</p>}
      {(st.adapters ?? []).map((a) => (
        <p key={a.id} className="muted">
          {a.name}: {a.running ? "on" : "off"} ({a.discovery}){a.error ? ` — ${a.error}` : ""}
        </p>
      ))}
      <p className="muted">
        Recent clients: {(st.clients ?? []).length === 0 ? "none" : (st.clients ?? []).map((c) => c.ip).join(", ")}
      </p>
      {st.qrSvg && (
        <div className="media-qr" aria-label="QR code for the media server URL" dangerouslySetInnerHTML={{ __html: st.qrSvg }} />
      )}
      {error && <p className="error">{error}</p>}
    </section>
  );
}
