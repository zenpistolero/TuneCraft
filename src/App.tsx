import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { AgentPanel } from "./AgentPanel";
import { AlbumGrid, forgetMissingThumbs } from "./AlbumGrid";
import { CoverBar, CoverFinder } from "./CoverArt";
import { SmartEditor } from "./SmartEditor";
import { TrackTable, clock } from "./TrackTable";
import { FfmpegPrompt } from "./FfmpegPrompt";
import { SettingsDialog } from "./SettingsDialog";
import type {
  AlbumRow,
  AppInfo,
  AudioDevice,
  PlayerStatus,
  PlaylistInfo,
  ScanProgress,
  ScanSummary,
  Settings,
  SmartRules,
  Source,
} from "./types";
import { DRM_WMA, NEEDS_FFMPEG } from "./types";
import "./App.css";

type View =
  | { kind: "songs" }
  | { kind: "albums" }
  | { kind: "album"; albumArtist: string; album: string; year: number | null }
  | { kind: "playlist"; id: number };

const ALBUM_SORTS: [string, string][] = [
  ["artist", "Artist"],
  ["album", "Album"],
  ["year", "Year"],
  ["recent", "Recently added"],
];

/** Cover of the album the current track belongs to (local art, or an applied online cover). */
function NowPlayingArt({ path, tick }: { path: string | null; tick: number }) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    setUrl(null);
    if (!path) return;
    let alive = true;
    let made: string | null = null;
    invoke<ArrayBuffer>("track_thumb", { path })
      .then((buf) => {
        if (!alive || buf.byteLength === 0) return;
        made = URL.createObjectURL(new Blob([buf], { type: "image/jpeg" }));
        setUrl(made);
      })
      .catch(() => {});
    return () => {
      alive = false;
      if (made) URL.revokeObjectURL(made);
    };
  }, [path, tick]);
  return url ? <img className="nowart" src={url} alt="" draggable={false} /> : null;
}

function App() {
  const [settings, setSettings] = useState<Settings>({ audioDevice: null, libraryFolder: null, onlineArt: false });
  const [devices, setDevices] = useState<AudioDevice[]>([]);
  const [showAgent, setShowAgent] = useState(false);
  const [searchInput, setSearchInput] = useState("");
  const [search, setSearch] = useState("");
  const [view, setView] = useState<View>({ kind: "songs" });
  const [albumSort, setAlbumSort] = useState(() => localStorage.getItem("tc.albumSort") ?? "artist");
  const [playlists, setPlaylists] = useState<PlaylistInfo[]>([]);
  const [reloadTick, setReloadTick] = useState(0);
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<PlayerStatus | null>(null);
  const [info, setInfo] = useState<AppInfo>({ audioNotice: null, watching: false, hashing: null });
  const [renaming, setRenaming] = useState(false);
  const [editingRules, setEditingRules] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [findingCover, setFindingCover] = useState(false);
  const viewKey = useRef("");
  const [showSettings, setShowSettings] = useState(false);
  // A play request that needs FFmpeg while it is off: the dialog offers to enable it, then replays it.
  const [ffmpegPrompt, setFfmpegPrompt] = useState<{ file: string | null; retry: [string, Record<string, unknown> | undefined] | null } | null>(null);
  const lastPrompted = useRef("");
  const lastDrm = useRef("");
  const askFfmpegRef = useRef<(m: string, r: [string, Record<string, unknown> | undefined] | null) => void>(() => {});

  const fail = (e: unknown) => setError(String(e));
  const askFfmpeg = (message: string, retry: [string, Record<string, unknown> | undefined] | null) => {
    if (settings.ffmpegDontAsk) {
      setError(message);
      return;
    }
    const m = message.match(new RegExp(NEEDS_FFMPEG + ": (.*?) needs FFmpeg"));
    setFfmpegPrompt({ file: m ? m[1] : null, retry });
  };
  askFfmpegRef.current = askFfmpeg;
  const run = (cmd: string, args?: Record<string, unknown>) =>
    invoke(cmd, args)
      .then(() => setError(null))
      .catch((e) => (String(e).includes(NEEDS_FFMPEG) ? askFfmpeg(String(e), [cmd, args]) : fail(e)));
  const refreshPlaylists = () => invoke<PlaylistInfo[]>("playlists").then(setPlaylists).catch(fail);

  useEffect(() => localStorage.setItem("tc.albumSort", albumSort), [albumSort]);

  useEffect(() => {
    invoke<Settings>("get_settings").then(setSettings).catch(fail);
    invoke<AudioDevice[]>("audio_devices").then(setDevices).catch(fail);
    refreshPlaylists();
    const poll = () =>
      invoke<PlayerStatus>("status")
        .then((s) => {
          setStatus(s);
          // A DRM-protected WMA cannot be played. Say so in plain language, once per file.
          if (s.error && s.error.includes(DRM_WMA)) {
            if (s.error !== lastDrm.current) {
              lastDrm.current = s.error;
              const mark = DRM_WMA + ": ";
              const at = s.error.indexOf(mark);
              setError(
                at >= 0
                  ? s.error.slice(at + mark.length)
                  : "This file is protected by DRM (Digital Rights Management) and cannot be played. The audio is locked in the file, and TuneCraft cannot unlock it.",
              );
            }
          } else {
            lastDrm.current = "";
            // A file in the middle of the queue needed FFmpeg and was skipped: offer it once per file.
            if (s.error && s.error.includes(NEEDS_FFMPEG) && s.error !== lastPrompted.current) {
              lastPrompted.current = s.error;
              askFfmpegRef.current(s.error, null);
            }
          }
        })
        .catch(() => {});
    const pollInfo = () => invoke<AppInfo>("app_info").then(setInfo).catch(() => {});
    poll();
    pollInfo();
    const timer = setInterval(poll, 500);
    const infoTimer = setInterval(pollInfo, 2000);
    const unlisten = [
      listen<ScanProgress>("scan-progress", (e) => setProgress(e.payload)),
      listen<ScanSummary>("scan-done", (e) => {
        const s = e.payload;
        setProgress(null);
        setMessage(
          s.filesFound + " files: " + s.added + " added, " + s.updated + " updated, " +
            s.removed + " removed, " + s.failed + " unreadable (" + (s.elapsedMs / 1000).toFixed(1) + " s)",
        );
        setReloadTick((t) => t + 1);
        refreshPlaylists();
      }),
      listen<{ moved: number; copied: number }>("relinked", (e) => {
        const { moved, copied } = e.payload;
        setMessage(
          (moved > 0 ? moved + " moved or renamed file(s) matched to their history" : "") +
            (moved > 0 && copied > 0 ? ", " : "") +
            (copied > 0 ? copied + " copy(ies) inherited ratings and counts" : ""),
        );
        setReloadTick((t) => t + 1);
        refreshPlaylists();
      }),
      listen<string>("scan-error", (e) => {
        setProgress(null);
        setError(e.payload);
      }),
    ];
    return () => {
      clearInterval(timer);
      clearInterval(infoTimer);
      unlisten.forEach((u) => u.then((f) => f()));
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const t = setTimeout(() => setSearch(searchInput), 150);
    return () => clearTimeout(t);
  }, [searchInput]);

  // Leaving a playlist or album resets its transient UI state.
  const goto = (v: View) => {
    setView(v);
    setRenaming(false);
    setEditingRules(false);
    setConfirmDelete(false);
    setFindingCover(false);
  };
  const coversChanged = () => {
    forgetMissingThumbs();
    setReloadTick((t) => t + 1);
  };

  const chooseFolder = async () => {
    const picked = await open({ directory: true, multiple: false, defaultPath: settings.libraryFolder ?? undefined });
    if (typeof picked === "string") setSettings({ ...settings, libraryFolder: picked });
  };
  const scan = () => {
    if (!settings.libraryFolder) return;
    setMessage(null);
    setProgress({ phase: "walking", done: 0, total: 0 });
    invoke("start_scan", { folder: settings.libraryFolder }).catch((e) => {
      setProgress(null);
      fail(e);
    });
  };
  const chooseDevice = (name: string) => {
    const value = name === "" ? null : name;
    invoke("set_audio_device", { name: value })
      .then(() => {
        setSettings({ ...settings, audioDevice: value });
        setError(null);
        setInfo({ ...info, audioNotice: null });
      })
      .catch(fail);
  };

  const newPlaylist = async (smart: boolean) => {
    try {
      const rules: SmartRules | null = smart
        ? { matchAny: false, rules: [{ field: "favorite", op: "is", value: true }], sorts: [], limit: null }
        : null;
      const id = await invoke<number>("playlist_create", { name: smart ? "New smart playlist" : "New playlist", rules });
      await refreshPlaylists();
      goto({ kind: "playlist", id });
      setRenaming(true);
      setEditingRules(smart);
    } catch (e) {
      fail(e);
    }
  };
  const addTo = async (id: number, what: { paths: string[] } | { source: Source }) => {
    try {
      let n: number;
      if ("paths" in what) {
        await invoke("playlist_add", { id, paths: what.paths });
        n = what.paths.length;
      } else {
        n = await invoke<number>("playlist_add_source", { id, source: what.source });
      }
      const name = playlists.find((p) => p.id === id)?.name ?? "playlist";
      setMessage("Added " + n + (n === 1 ? " song" : " songs") + " to " + name);
      setError(null);
      refreshPlaylists();
      if (view.kind === "playlist" && view.id === id) setReloadTick((t) => t + 1);
    } catch (e) {
      fail(e);
    }
  };

  const current = view.kind === "playlist" ? playlists.find((p) => p.id === view.id) : undefined;
  const base: Source =
    view.kind === "album"
      ? { kind: "album", albumArtist: view.albumArtist, album: view.album }
      : view.kind === "playlist"
        ? { kind: "playlist", id: view.id }
        : { kind: "library", search, sorts: [] };
  const tableKey = view.kind === "songs" ? "songs" : view.kind === "album" ? "album:" + view.albumArtist + "/" + view.album : "playlist:" + (view as { id: number }).id;
  viewKey.current = tableKey;

  const exportPlaylist = async () => {
    if (!current) return;
    const dest = await save({ defaultPath: current.name + ".m3u8", filters: [{ name: "M3U8 playlist", extensions: ["m3u8"] }] });
    if (typeof dest === "string") {
      invoke<string>("playlist_export", { id: current.id, dest })
        .then((p) => {
          setMessage("Exported to " + p);
          setError(null);
        })
        .catch(fail);
    }
  };
  const rename = (name: string) => {
    setRenaming(false);
    if (current && name.trim() !== "" && name !== current.name) {
      invoke("playlist_rename", { id: current.id, name }).then(refreshPlaylists).catch(fail);
    }
  };
  const deletePlaylist = () => {
    if (!current) return;
    if (!confirmDelete) {
      setConfirmDelete(true);
      return;
    }
    invoke("playlist_delete", { id: current.id })
      .then(() => {
        refreshPlaylists();
        goto({ kind: "songs" });
      })
      .catch(fail);
  };
  const saveRules = (rules: SmartRules) => {
    if (!current) return;
    invoke("playlist_set_rules", { id: current.id, rules })
      .then(() => {
        setEditingRules(false);
        setError(null);
        refreshPlaylists();
        setReloadTick((t) => t + 1);
      })
      .catch(fail);
  };

  const pct = progress && progress.total > 0 ? (100 * progress.done) / progress.total : 0;
  const savedMissing = settings.audioDevice !== null && !devices.some((d) => d.name === settings.audioDevice);
  const navClass = (active: boolean) => "nav" + (active ? " active" : "");

  return (
    <div className="app">
      <header className="toolbar">
        <button onClick={chooseFolder}>Choose folder…</button>
        <span className="folder" title={settings.libraryFolder ?? ""}>
          {settings.libraryFolder ?? "No library folder chosen"}
        </span>
        {info.watching && <span className="watching" title="New, changed and removed files are picked up automatically">● watching</span>}
        <button onClick={scan} disabled={!settings.libraryFolder || progress !== null}>
          Scan
        </button>
        <button onClick={() => setShowSettings(true)} title="Settings, including extra formats (FFmpeg)">Settings</button>
        <input className="search" type="search" placeholder="Search" value={searchInput} onChange={(e) => setSearchInput(e.target.value)} />
        <select value={settings.audioDevice ?? ""} onChange={(e) => chooseDevice(e.target.value)}>
          <option value="">Default output</option>
          {savedMissing && <option value={settings.audioDevice ?? ""}>{settings.audioDevice + " (not connected)"}</option>}
          {devices.map((d) => (
            <option key={d.name} value={d.name}>
              {(d.isHdmi ? "⚠ " : "") + d.name + (d.isHdmi ? " (HDMI / display)" : "")}
            </option>
          ))}
        </select>
        <button onClick={() => setShowAgent(true)} title="Let scripts and AI agents control TuneCraft">
          Agent control
        </button>
      </header>
      {showAgent && <AgentPanel onClose={() => setShowAgent(false)} />}

      {(progress || message || error || info.audioNotice || info.hashing) && (
        <div className="notice">
          {progress && (
            <>
              {progress.phase === "walking"
                ? "Finding files… " + progress.done
                : "Reading tags… " + progress.done + " / " + progress.total}
              <progress max={100} value={progress.phase === "walking" ? undefined : pct} />
            </>
          )}
          {!progress && message}
          {info.hashing && (
            <span style={{ opacity: 0.7 }}>
              {" "}Matching files for move tracking… {info.hashing.done} / {info.hashing.total}
            </span>
          )}
          {info.audioNotice && <span className="warn"> {info.audioNotice}</span>}
          {error && <span className="error"> {error}</span>}
        </div>
      )}

      <div className="main">
        <nav className="side">
          <button className={navClass(view.kind === "songs")} onClick={() => goto({ kind: "songs" })}>
            Songs
          </button>
          <button className={navClass(view.kind === "albums" || view.kind === "album")} onClick={() => goto({ kind: "albums" })}>
            Albums
          </button>
          <div className="sidehead">
            <span>Playlists</span>
            <button onClick={() => newPlaylist(false)} title="New playlist">
              +
            </button>
            <button onClick={() => newPlaylist(true)} title="New smart playlist">
              ✦+
            </button>
          </div>
          {playlists.map((p) => (
            <button key={p.id} className={navClass(view.kind === "playlist" && view.id === p.id)} onClick={() => goto({ kind: "playlist", id: p.id })}>
              <span className="pname">{(p.smart ? "✦ " : "♫ ") + p.name}</span>
              <span className="n">{p.tracks}</span>
            </button>
          ))}
        </nav>

        <section className="content">
          {view.kind === "albums" && (
            <>
              <div className="viewbar">
                <h2>Albums</h2>
                <label>
                  Sort{" "}
                  <select value={albumSort} onChange={(e) => setAlbumSort(e.target.value)}>
                    {ALBUM_SORTS.map(([k, label]) => (
                      <option key={k} value={k}>
                        {label}
                      </option>
                    ))}
                  </select>
                </label>
                <CoverBar
                  enabled={settings.onlineArt}
                  onEnabled={(on) => setSettings({ ...settings, onlineArt: on })}
                  onChanged={coversChanged}
                  onError={fail}
                />
              </div>
              <AlbumGrid
                search={search}
                sort={albumSort}
                reloadTick={reloadTick}
                onError={fail}
                onOpen={(a: AlbumRow) => goto({ kind: "album", albumArtist: a.albumArtist, album: a.album, year: a.year })}
              />
            </>
          )}

          {view.kind === "album" && (
            <div className="viewbar">
              <button onClick={() => goto({ kind: "albums" })}>← Albums</button>
              <h2>{view.album}</h2>
              <span className="meta">{(view.albumArtist || "Unknown Artist") + (view.year ? " · " + view.year : "")}</span>
              <button onClick={() => run("source_play", { source: base, offset: 0 })}>▶ Play album</button>
              <button onClick={() => setFindingCover(true)}>Find cover online…</button>
            </div>
          )}

          {view.kind === "playlist" && current && (
            <>
              <div className="viewbar">
                {renaming ? (
                  <input
                    className="rename"
                    autoFocus
                    defaultValue={current.name}
                    onBlur={(e) => rename(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") rename(e.currentTarget.value);
                      if (e.key === "Escape") setRenaming(false);
                    }}
                  />
                ) : (
                  <h2 onClick={() => setRenaming(true)} title="Click to rename">
                    {current.name}
                  </h2>
                )}
                <span className="meta">
                  {(current.smart ? "Smart playlist · " : "") + current.tracks + " songs" + (current.missing > 0 ? " · " + current.missing + " missing" : "")}
                </span>
                <button onClick={() => run("source_play", { source: base, offset: 0 })} disabled={current.tracks === 0}>
                  ▶ Play
                </button>
                <button onClick={exportPlaylist}>Export M3U8…</button>
                {current.smart && <button onClick={() => setEditingRules(!editingRules)}>{editingRules ? "Hide rules" : "Edit rules"}</button>}
                <button className={confirmDelete ? "danger" : ""} onClick={deletePlaylist} onBlur={() => setConfirmDelete(false)}>
                  {confirmDelete ? "Click again to delete" : "Delete"}
                </button>
              </div>
              {current.smart && editingRules && current.rules && (
                <SmartEditor initial={current.rules} onSave={saveRules} onCancel={() => setEditingRules(false)} />
              )}
            </>
          )}

          {(view.kind === "songs" || view.kind === "album" || (view.kind === "playlist" && current)) && (
            <TrackTable
              key={tableKey}
              base={base}
              reloadTick={reloadTick}
              status={status}
              playlists={playlists}
              manualId={view.kind === "playlist" && current && !current.smart ? current.id : null}
              onAdd={addTo}
              onChanged={refreshPlaylists}
              onError={fail}
            />
          )}
        </section>
      </div>

      {findingCover && view.kind === "album" && (
        <CoverFinder
          albumArtist={view.albumArtist}
          album={view.album}
          enabled={settings.onlineArt}
          onClose={() => setFindingCover(false)}
          onChanged={coversChanged}
          onError={fail}
        />
      )}

      <footer className="player">
        <NowPlayingArt path={status && status.state !== "stopped" ? status.path : null} tick={reloadTick} />
        <button onClick={() => run("pause")}>Pause</button>
        <button onClick={() => run("resume")}>Resume</button>
        <button onClick={() => run("next")}>Next</button>
        <button onClick={() => run("stop")}>Stop</button>
        <span className="now">
          {status && status.state !== "stopped" && status.path
            ? status.state + ": " + status.path.split(/[\\/]/).pop()
            : "Stopped"}
        </span>
        {status && status.durationSecs !== null && (
          <label className="seek">
            {clock(status.positionSecs)}
            <input
              type="range"
              min={0}
              max={status.durationSecs}
              step={1}
              value={Math.min(status.positionSecs, status.durationSecs)}
              onChange={(e) => run("seek", { secs: Number(e.target.value) })}
            />
            {clock(status.durationSecs)}
          </label>
        )}
        <label>
          Vol
          <input type="range" min={0} max={1} step={0.05} defaultValue={1} onChange={(e) => run("set_volume", { volume: Number(e.target.value) })} />
        </label>
      </footer>
      {showSettings && (
        <SettingsDialog
          onClose={() => {
            setShowSettings(false);
            invoke<Settings>("get_settings").then(setSettings).catch(fail);
          }}
        />
      )}
      {ffmpegPrompt && (
        <FfmpegPrompt
          fileName={ffmpegPrompt.file}
          onClose={() => {
            setFfmpegPrompt(null);
            invoke<Settings>("get_settings").then(setSettings).catch(fail);
          }}
          onEnabled={() => {
            const retry = ffmpegPrompt.retry;
            setFfmpegPrompt(null);
            if (retry) run(retry[0], retry[1]);
          }}
        />
      )}
    </div>
  );
}

export default App;


