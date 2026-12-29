import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open, save } from "@tauri-apps/plugin-dialog";
import { AgentPanel } from "./AgentPanel";
import { AlbumGrid, forgetMissingThumbs } from "./AlbumGrid";
import { ColumnBrowser, emptyBrowser, type BrowserSel } from "./ColumnBrowser";
import { CoverBar, CoverFinder } from "./CoverArt";
import { SmartEditor } from "./SmartEditor";
import { TagEditor } from "./TagEditor";
import { TrackTable } from "./TrackTable";
import { FfmpegPrompt } from "./FfmpegPrompt";
import { SettingsDialog } from "./SettingsDialog";
import { SunoPanel } from "./SunoPanel";
import { Problems } from "./Problems";
import { IngestPanel } from "./Ingest";
import { Audit } from "./Audit";
import { Toolbar, type LibraryView } from "./Toolbar";
import { QueuePanel } from "./QueuePanel";
import { MiniPlayer } from "./MiniPlayer";
import { PlaylistTree } from "./PlaylistTree";
import { HelpViewer } from "./HelpViewer";
import { HelpTip, helpTitle } from "./HelpTip";
import { applyTheme, normalizeTheme, type Theme } from "./theme";
import type {
  AlbumRow,
  AppInfo,
  AudioDevice,
  ItunesPreview,
  M3uImport,
  PlayerStatus,
  PlaylistFolder,
  PlaylistInfo,
  ScanProgress,
  ScanSummary,
  SessionState,
  Settings,
  SmartRules,
  SortKey,
  Source,
  Track,
  UiSession,
} from "./types";
import { DRM_WMA, NEEDS_FFMPEG } from "./types";
import "./App.css";

type View =
  | { kind: "songs" }
  | { kind: "albums" }
  | { kind: "album"; albumArtist: string; album: string; year: number | null }
  | { kind: "playlist"; id: number }
  | { kind: "playlists" };

const ALBUM_SORTS: [string, string][] = [
  ["artist", "Artist"],
  ["album", "Album"],
  ["year", "Year"],
  ["recent", "Recently added"],
];

function App() {
  const [settings, setSettings] = useState<Settings>({ audioDevice: null, libraryFolder: null, libraryFolders: [], onlineArt: false, theme: "system", restoreSession: true });
  const [theme, setTheme] = useState<Theme>(() => normalizeTheme(localStorage.getItem("tc.theme")));
  const [queueOpen, setQueueOpen] = useState(() => localStorage.getItem("tc.queue") === "1");
  const [mini, setMini] = useState(false);
  const [alwaysOnTop, setAlwaysOnTop] = useState(false);
  const savedWindow = useRef<{ w: number; h: number; minW: number; minH: number } | null>(null);
  const mutedVol = useRef(1);
  const [browser, setBrowser] = useState<BrowserSel>(emptyBrowser);
  const [showBrowser, setShowBrowser] = useState(() => localStorage.getItem("tc.browser") === "1");
  const [itunesPreview, setItunesPreview] = useState<{ path: string; preview: ItunesPreview } | null>(null);
  const [devices, setDevices] = useState<AudioDevice[]>([]);
  const [showAgent, setShowAgent] = useState(false);
  const [searchInput, setSearchInput] = useState("");
  const [search, setSearch] = useState("");
  const [view, setView] = useState<View>({ kind: "songs" });
  const [albumSort, setAlbumSort] = useState(() => localStorage.getItem("tc.albumSort") ?? "artist");
  const [playlists, setPlaylists] = useState<PlaylistInfo[]>([]);
  const [playlistFolders, setPlaylistFolders] = useState<PlaylistFolder[]>([]);
  const [sessionTick, setSessionTick] = useState(0);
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
  const lastPlaylist = useRef<number | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const [showProblems, setShowProblems] = useState(false);
  const [showIngest, setShowIngest] = useState(false);
  const [showAudit, setShowAudit] = useState(false);
  const [showHelp, setShowHelp] = useState(false);
  const [libraryFilter, setLibraryFilter] = useState<"all" | "suno" | "hidden">("all");
  const [sunoTrack, setSunoTrack] = useState<Track | null>(null);
  const [selectedTrack, setSelectedTrack] = useState<Track | null>(null);
  const [ingestNote, setIngestNote] = useState<string | null>(null);
  const [editingTags, setEditingTags] = useState<Track[] | null>(null);
  const [problemCount, setProblemCount] = useState(0);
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
  const refreshPlaylists = () => {
    invoke<PlaylistInfo[]>("playlists").then(setPlaylists).catch(fail);
    invoke<PlaylistFolder[]>("playlist_folders").then(setPlaylistFolders).catch(fail);
  };
  const changeTheme = (next: Theme) => {
    setTheme(next);
    applyTheme(next);
    invoke<Settings>("set_theme", { theme: next }).then(setSettings).catch(fail);
  };

  useEffect(() => localStorage.setItem("tc.albumSort", albumSort), [albumSort]);
  useEffect(() => localStorage.setItem("tc.queue", queueOpen ? "1" : "0"), [queueOpen]);

  const enterMini = async () => {
    try {
      const win = getCurrentWindow();
      const size = await win.innerSize();
      const factor = await win.scaleFactor();
      savedWindow.current = {
        w: size.width / factor,
        h: size.height / factor,
        minW: 640,
        minH: 420,
      };
      await win.setMinSize(new LogicalSize(360, 140));
      await win.setSize(new LogicalSize(440, 176));
      setMini(true);
    } catch (e) {
      fail(e);
    }
  };
  const leaveMini = async () => {
    try {
      const win = getCurrentWindow();
      await win.setAlwaysOnTop(false);
      setAlwaysOnTop(false);
      const prev = savedWindow.current;
      await win.setMinSize(new LogicalSize(prev?.minW ?? 640, prev?.minH ?? 420));
      if (prev) await win.setSize(new LogicalSize(prev.w, prev.h));
      setMini(false);
    } catch (e) {
      fail(e);
    }
  };
  const toggleMini = () => {
    if (mini) void leaveMini();
    else void enterMini();
  };
  const setOnTop = (on: boolean) => {
    setAlwaysOnTop(on);
    getCurrentWindow()
      .setAlwaysOnTop(on)
      .catch(fail);
  };

  useEffect(() => {
    const typing = (el: EventTarget | null) => {
      if (!(el instanceof HTMLElement)) return false;
      const tag = el.tagName;
      return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || el.isContentEditable;
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "F1") {
        e.preventDefault();
        setShowHelp(true);
        return;
      }
      if (typing(e.target)) return;
      const vol = status?.volume ?? 1;
      if (vol > 0.001) mutedVol.current = vol;
      if (e.ctrlKey && e.shiftKey && (e.key === "m" || e.key === "M")) {
        e.preventDefault();
        toggleMini();
      } else if (e.code === "Space") {
        e.preventDefault();
        run(status?.state === "playing" ? "pause" : "resume");
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        run("seek", { secs: Math.max(0, (status?.positionSecs ?? 0) - 5) });
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        const next = (status?.positionSecs ?? 0) + 5;
        const max = status?.durationSecs ?? next;
        run("seek", { secs: Math.min(max, next) });
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        run("set_volume", { volume: Math.min(1, vol + 0.05) });
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        run("set_volume", { volume: Math.max(0, vol - 0.05) });
      } else if ((e.key === "m" || e.key === "M") && !e.ctrlKey && !e.metaKey) {
        run("set_volume", { volume: vol <= 0.001 ? mutedVol.current || 1 : 0 });
      } else if (e.key === "s" || e.key === "S") {
        run("set_shuffle", { on: !(status?.shuffle ?? false) });
      } else if (e.key === "r" || e.key === "R") {
        const order: PlayerStatus["repeat"][] = ["off", "all", "one"];
        const cur = status?.repeat ?? "off";
        run("set_repeat", { mode: order[(order.indexOf(cur) + 1) % 3] });
      } else if (e.key === "q" || e.key === "Q") {
        setQueueOpen((v) => !v);
      } else if ((e.key === "h" || e.key === "H") && selectedTrack) {
        invoke("set_hidden", { path: selectedTrack.path, hidden: !selectedTrack.hidden })
          .then(() => setReloadTick((t) => t + 1))
          .catch(fail);
      } else if ((e.key === "i" || e.key === "I") && selectedTrack?.source === "suno") {
        setSunoTrack(selectedTrack);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // status and mini are read live; rebind when they change so shortcuts stay accurate.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [status, mini]);

  useEffect(() => {
    invoke<Settings>("get_settings")
      .then((s) => {
        setSettings(s);
        const next = normalizeTheme(s.theme);
        setTheme(next);
        applyTheme(next);
        if (s.restoreSession === false) return;
        return invoke<SessionState>("get_session").then((session) => {
          const ui = session.ui;
          if (ui.search) {
            setSearchInput(ui.search);
            setSearch(ui.search);
          }
          if (ui.albumSort) setAlbumSort(ui.albumSort);
          setShowBrowser(!!ui.showBrowser);
          setBrowser({ genres: ui.genres ?? [], artists: ui.artists ?? [], albums: ui.albums ?? [] });
          setQueueOpen(!!ui.queueOpen);
          if (ui.sorts?.length) localStorage.setItem("tc.sorts", JSON.stringify(ui.sorts));
          setSessionTick((n) => n + 1);
          if (ui.view === "albums") setView({ kind: "albums" });
          else if (ui.view === "album" && ui.album) {
            setView({ kind: "album", albumArtist: ui.albumArtist, album: ui.album, year: ui.albumYear });
          } else if (ui.view === "playlist" && ui.playlistId) setView({ kind: "playlist", id: ui.playlistId });
          else if (ui.view === "playlists") setView({ kind: "playlists" });
          else setView({ kind: "songs" });
        });
      })
      .catch(fail);
    invoke<AudioDevice[]>("audio_devices").then(setDevices).catch(fail);
    invoke<number>("scan_problem_count").then(setProblemCount).catch(() => {});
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
            s.removed + " removed, " + s.failed + " skipped, " + s.problems +
            " problem files (" + (s.elapsedMs / 1000).toFixed(1) + " s)" +
            (s.skippedOffline ? ", " + s.skippedOffline + " folder(s) offline" : ""),
        );
        setProblemCount(s.problems);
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

  const folders = settings.libraryFolders?.length ? settings.libraryFolders : settings.libraryFolder ? [settings.libraryFolder] : [];
  const roots = info.libraryRoots ?? folders.map((path) => ({ path, online: true }));
  const offlineRoots = roots.filter((r) => !r.online);
  const chooseFolder = async () => {
    const picked = await open({ directory: true, multiple: false, defaultPath: folders[0] ?? undefined });
    if (typeof picked === "string") {
      invoke<Settings>("add_library_folder", { folder: picked })
        .then(() => invoke<Settings>("get_settings").then(setSettings))
        .catch(fail);
    }
  };
  const scan = () => {
    if (folders.length === 0) return;
    setMessage(null);
    setProgress({ phase: "walking", done: 0, total: 0 });
    invoke("start_scan", { folder: null }).catch((e) => {
      setProgress(null);
      fail(e);
    });
  };
  const importM3u = async () => {
    const picked = await open({ multiple: false, filters: [{ name: "Playlist", extensions: ["m3u", "m3u8"] }] });
    if (typeof picked !== "string") return;
    invoke<M3uImport>("playlist_import_m3u", { path: picked })
      .then((r) => {
        setMessage("Imported " + r.name + ": " + r.matched + " matched, " + r.unmatched + " unmatched");
        refreshPlaylists();
        if (r.playlistId) goto({ kind: "playlist", id: r.playlistId });
      })
      .catch(fail);
  };
  const importItunes = async () => {
    const picked = await open({ multiple: false, filters: [{ name: "Apple Library", extensions: ["xml"] }] });
    if (typeof picked !== "string") return;
    invoke<ItunesPreview>("itunes_preview", { path: picked })
      .then((preview) => setItunesPreview({ path: picked, preview }))
      .catch(fail);
  };
  const applyItunes = () => {
    if (!itunesPreview) return;
    invoke<ItunesPreview>("itunes_apply", { path: itunesPreview.path })
      .then((r) => {
        setItunesPreview(null);
        setMessage(
          "Imported Apple library: " + r.matched + " tracks matched, " + r.ratings + " ratings, " +
            r.playlists.length + " playlists",
        );
        setReloadTick((t) => t + 1);
        refreshPlaylists();
      })
      .catch(fail);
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

  useEffect(() => {
    if (settings.restoreSession === false) return;
    const sorts: SortKey[] = (() => {
      try {
        const v = JSON.parse(localStorage.getItem("tc.sorts") ?? "[]");
        return Array.isArray(v) ? v : [];
      } catch {
        return [];
      }
    })();
    const ui: UiSession = {
      view: view.kind,
      albumArtist: view.kind === "album" ? view.albumArtist : "",
      album: view.kind === "album" ? view.album : "",
      albumYear: view.kind === "album" ? view.year : null,
      playlistId: view.kind === "playlist" ? view.id : null,
      search,
      sorts,
      albumSort,
      showBrowser,
      genres: browser.genres,
      artists: browser.artists,
      albums: browser.albums,
      queueOpen,
    };
    const t = setTimeout(() => {
      invoke("save_ui_session", { ui }).catch(() => {});
    }, 400);
    return () => clearTimeout(t);
  }, [view, search, albumSort, showBrowser, browser, queueOpen, settings.restoreSession]);

  const current = view.kind === "playlist" ? playlists.find((p) => p.id === view.id) : undefined;
  const base: Source =
    view.kind === "album"
      ? { kind: "album", albumArtist: view.albumArtist, album: view.album }
      : view.kind === "playlist"
        ? { kind: "playlist", id: view.id }
        : {
            kind: "library",
            search,
            sorts: [],
            genres: browser.genres,
            artists: browser.artists,
            albums: browser.albums,
            source: libraryFilter === "suno" ? "suno" : "",
            hiddenOnly: libraryFilter === "hidden",
            showHidden: libraryFilter === "hidden",
          };
  const tableKey =
    view.kind === "songs"
      ? "songs"
      : view.kind === "album"
        ? "album:" + view.albumArtist + "/" + view.album
        : view.kind === "playlist"
          ? "playlist:" + view.id
          : "playlists";
  viewKey.current = tableKey + ":" + sessionTick;
  if (view.kind === "playlist") lastPlaylist.current = view.id;

  const libraryView: LibraryView =
    view.kind === "songs" ? "songs" : view.kind === "albums" || view.kind === "album" ? "albums" : "playlists";
  const showView = (next: LibraryView) => {
    if (next === "songs") {
      goto({ kind: "songs" });
      return;
    }
    if (next === "albums") {
      if (view.kind !== "albums") goto({ kind: "albums" });
      return;
    }
    if (view.kind === "playlist" || view.kind === "playlists") return;
    const pick = playlists.find((p) => p.id === lastPlaylist.current) ?? playlists[0];
    goto(pick ? { kind: "playlist", id: pick.id } : { kind: "playlists" });
  };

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
  if (mini) {
    return (
      <div className="app mini-app">
        <MiniPlayer
          status={status}
          artTick={reloadTick}
          alwaysOnTop={alwaysOnTop}
          onAlwaysOnTop={setOnTop}
          onPrevious={() => run("previous")}
          onPlayPause={() => run(status?.state === "playing" ? "pause" : "resume")}
          onNext={() => run("next")}
          onSeek={(secs) => run("seek", { secs })}
          onVolume={(volume) => run("set_volume", { volume })}
          onRestore={() => void leaveMini()}
        />
        {showHelp && <HelpViewer onClose={() => setShowHelp(false)} />}
      </div>
    );
  }

  return (
    <div className="app">
      <Toolbar
        status={status}
        artTick={reloadTick}
        devices={devices}
        device={settings.audioDevice}
        deviceMissing={savedMissing}
        search={searchInput}
        view={libraryView}
        onPrevious={() => run("previous")}
        onPlayPause={() => run(status?.state === "playing" ? "pause" : "resume")}
        onNext={() => run("next")}
        onShuffle={(on) => run("set_shuffle", { on })}
        onRepeat={(mode) => run("set_repeat", { mode })}
        onSeek={(secs) => run("seek", { secs })}
        onRate={(path, rating) => {
          invoke("set_rating", { path, rating })
            .then(() => {
              setError(null);
              setReloadTick((t) => t + 1);
            })
            .catch(fail);
        }}
        onVolume={(volume) => run("set_volume", { volume })}
        onDevice={chooseDevice}
        onView={showView}
        onSearch={setSearchInput}
        onSettings={() => setShowSettings(true)}
        queueOpen={queueOpen}
        onQueue={() => setQueueOpen((v) => !v)}
        onMini={toggleMini}
        theme={theme}
        onTheme={changeTheme}
        onHelp={() => setShowHelp(true)}
      />
      {showHelp && <HelpViewer onClose={() => setShowHelp(false)} />}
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
          {!progress && (ingestNote || message)}
          {!progress && problemCount > 0 && (
            <button type="button" onClick={() => setShowProblems(true)}>
              Show problem files
            </button>
          )}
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
          <div className="library">
            <span className="help-row">
              <button type="button" onClick={chooseFolder} title={helpTitle("addFolder")}>Add folder…</button>
              <HelpTip id="addFolder" />
            </span>
            {roots.length === 0 && <span className="folder">No library folder chosen</span>}
            {roots.map((r) => (
              <span key={r.path} className={"folder" + (r.online ? "" : " offline")} title={r.path}>
                {r.path}{r.online ? "" : " (offline)"}
              </span>
            ))}
            {info.watching && (
              <span className="watching" title="New, changed and removed files are picked up automatically">
                ● watching
              </span>
            )}
            {offlineRoots.length > 0 && (
              <span className="warn" title="Tracks on an offline drive stay in the library until the drive is back">
                {offlineRoots.length} folder{offlineRoots.length === 1 ? "" : "s"} offline
              </span>
            )}
            <span className="help-row">
              <button type="button" onClick={scan} disabled={folders.length === 0 || progress !== null} title={helpTitle("scan")}>
                Scan
              </button>
              <HelpTip id="scan" />
            </span>
            <span className="help-row">
              <button type="button" onClick={() => setShowIngest(true)} title={helpTitle("ingest")}>
                Ingest
              </button>
              <HelpTip id="ingest" />
            </span>
            <span className="help-row">
              <button type="button" onClick={() => setShowAudit(true)} title={helpTitle("duplicates")}>
                Duplicates
              </button>
              <HelpTip id="duplicates" />
            </span>
            {problemCount > 0 && (
              <span className="help-row">
                <button type="button" onClick={() => setShowProblems(true)} title={helpTitle("problems")}>
                  Problems <span className="n">{problemCount}</span>
                </button>
                <HelpTip id="problems" />
              </span>
            )}
            <span className="help-row">
              <button type="button" onClick={() => setShowAgent(true)} title={helpTitle("agent")}>
                Agent control
              </button>
              <HelpTip id="agent" />
            </span>
            <span className="help-row">
              <button type="button" className={libraryFilter === "suno" ? "active" : ""} onClick={() => { setLibraryFilter("suno"); goto({ kind: "songs" }); }} title={helpTitle("sunoFilter")}>
                Suno
              </button>
              <HelpTip id="sunoFilter" />
            </span>
            <span className="help-row">
              <button type="button" className={libraryFilter === "hidden" ? "active" : ""} onClick={() => { setLibraryFilter("hidden"); goto({ kind: "songs" }); }} title={helpTitle("hiddenFilter")}>
                Hidden
              </button>
              <HelpTip id="hiddenFilter" />
            </span>
            <span className="help-row">
              <button type="button" className={libraryFilter === "all" ? "active" : ""} onClick={() => setLibraryFilter("all")} title={helpTitle("allSongs")}>
                All songs
              </button>
              <HelpTip id="allSongs" />
            </span>
          </div>
          <div className="sidehead">
            <span>Playlists</span>
            <button onClick={() => newPlaylist(false)} title={helpTitle("newPlaylist")}>
              +
            </button>
            <HelpTip id="newPlaylist" />
            <button onClick={() => newPlaylist(true)} title={helpTitle("newSmart")}>
              ✦+
            </button>
            <HelpTip id="newSmart" />
            <button
              onClick={() => {
                invoke<number>("playlist_folder_create", { name: "New folder", parentId: null })
                  .then(() => refreshPlaylists())
                  .catch(fail);
              }}
              title={helpTitle("newFolder")}
            >
              📁+
            </button>
            <HelpTip id="newFolder" />
            <button onClick={importM3u} title={helpTitle("importM3u")}>
              ↧
            </button>
            <HelpTip id="importM3u" />
          </div>
          <PlaylistTree
            playlists={playlists}
            folders={playlistFolders}
            activeId={view.kind === "playlist" ? view.id : null}
            onOpen={(id) => goto({ kind: "playlist", id })}
            onMovePlaylist={(playlistId, folderId) => {
              invoke("playlist_set_folder", { id: playlistId, folderId }).then(refreshPlaylists).catch(fail);
            }}
            onRenameFolder={(id, name) => {
              invoke("playlist_folder_rename", { id, name }).then(refreshPlaylists).catch(fail);
            }}
            onDeleteFolder={(id) => {
              invoke("playlist_folder_delete", { id }).then(refreshPlaylists).catch(fail);
            }}
            onMoveFolder={(id, parentId) => {
              invoke("playlist_folder_move", { id, parentId }).then(refreshPlaylists).catch(fail);
            }}
          />
        </nav>

        <section className="content">
          {view.kind === "playlists" && (
            <div className="empty-view">
              <p>No playlists yet.</p>
              <p className="muted">Use + for a playlist, or ✦+ for a smart playlist.</p>
            </div>
          )}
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
              <button onClick={() => setFindingCover(true)} title={helpTitle("findCover")}>Find cover online…</button>
              <HelpTip id="findCover" />
              <button
                title={helpTitle("editTags")}
                onClick={() =>
                  invoke<Track[]>("source_page", { source: base, offset: 0, limit: 1000 })
                    .then(setEditingTags)
                    .catch(fail)
                }
              >
                Edit tags…
              </button>
              <HelpTip id="editTags" />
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
                <button onClick={exportPlaylist} title={helpTitle("exportPlaylist")}>Export M3U8…</button>
                <HelpTip id="exportPlaylist" />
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

          {view.kind === "songs" && (
            <div className="viewbar">
              <label className="check">
                <input
                  type="checkbox"
                  checked={showBrowser}
                  onChange={(e) => {
                    setShowBrowser(e.target.checked);
                    localStorage.setItem("tc.browser", e.target.checked ? "1" : "0");
                  }}
                />
                Column browser
              </label>
              <HelpTip id="columnBrowser" />
              <button type="button" onClick={importItunes} title={helpTitle("importItunes")}>Import Apple library…</button>
              <HelpTip id="importItunes" />
            </div>
          )}
          {view.kind === "songs" && showBrowser && (
            <ColumnBrowser search={search} sel={browser} reloadTick={reloadTick} onChange={setBrowser} onError={fail} />
          )}

          {(view.kind === "songs" || view.kind === "album" || (view.kind === "playlist" && current)) && (
            <>
            <TrackTable
              offlineRoots={offlineRoots.map((r) => r.path)}
              key={tableKey + ":" + sessionTick}
              base={base}
              reloadTick={reloadTick}
              status={status}
              playlists={playlists}
              manualId={view.kind === "playlist" && current && !current.smart ? current.id : null}
              onAdd={addTo}
              onChanged={refreshPlaylists}
              onError={fail}
              onEditTags={setEditingTags}
              onPlayNext={(paths) => run("queue_play_next", { paths })}
              onAddQueue={(paths) => run("queue_add", { paths })}
              onSelect={setSelectedTrack}
            />
            {sunoTrack && (
              <SunoPanel track={sunoTrack} status={status} onClose={() => setSunoTrack(null)} onError={fail} onChanged={() => setReloadTick((t) => t + 1)} />
            )}
            </>
          )}
        </section>
        {queueOpen && (
          <QueuePanel status={status} tick={reloadTick} onError={fail} onClose={() => setQueueOpen(false)} />
        )}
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

      {itunesPreview && (
        <div className="modal-backdrop" onClick={() => setItunesPreview(null)}>
          <div className="modal" role="dialog" aria-label="Import Apple library" onClick={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <h2>Import Apple library</h2>
              <button onClick={() => setItunesPreview(null)}>Close</button>
            </div>
            <p>
              {itunesPreview.preview.matched} of {itunesPreview.preview.tracksInFile} tracks matched
              ({itunesPreview.preview.unmatched} unmatched). {itunesPreview.preview.ratings} ratings,{" "}
              {itunesPreview.preview.playCounts} play counts, {itunesPreview.preview.skipCounts} skip counts.
            </p>
            <p>{itunesPreview.preview.playlists.length} user playlist(s) will be created. Music files are not changed.</p>
            {itunesPreview.preview.skippedPlaylists.length > 0 && (
              <p className="muted">Skipped built-in or smart playlists: {itunesPreview.preview.skippedPlaylists.join(", ")}</p>
            )}
            <div className="ff-buttons">
              <button className="primary" onClick={applyItunes}>Apply</button>
              <button onClick={() => setItunesPreview(null)}>Cancel</button>
            </div>
          </div>
        </div>
      )}
      {editingTags && editingTags.length > 0 && (
        <TagEditor
          tracks={editingTags}
          onClose={() => setEditingTags(null)}
          onApplied={() => setReloadTick((n) => n + 1)}
          onError={fail}
        />
      )}
      {showProblems && <Problems onClose={() => setShowProblems(false)} />}
      {showIngest && (
        <IngestPanel
          libraryFolders={folders}
          onClose={() => setShowIngest(false)}
          onStarted={() => {
            setIngestNote("Ingest started. Music files are not being changed.");
            const poll = () =>
              invoke<{ running: boolean; phase: string; error: string | null; summary: { filesFound: number; problems: number } | null }>("ingest_status")
                .then((st) => {
                  if (st.running) {
                    setIngestNote("Ingest: " + st.phase);
                    setTimeout(poll, 400);
                    return;
                  }
                  if (st.error) setError(st.error);
                  else if (st.summary)
                    setMessage(
                      "Ingest finished: " + st.summary.filesFound + " files, " + st.summary.problems + " problem files. Disk was not written.",
                    );
                  setIngestNote(null);
                  setReloadTick((t) => t + 1);
                  invoke<number>("scan_problem_count").then(setProblemCount).catch(() => {});
                  invoke<Settings>("get_settings").then(setSettings).catch(() => {});
                })
                .catch(fail);
            poll();
          }}
          onError={fail}
        />
      )}
      {showAudit && <Audit onClose={() => setShowAudit(false)} />}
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


