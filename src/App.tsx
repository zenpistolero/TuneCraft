import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { useVirtualizer } from "@tanstack/react-virtual";
import "./App.css";

interface AudioDevice {
  name: string;
  isDefault: boolean;
}
interface Settings {
  audioDevice: string | null;
  libraryFolder: string | null;
}
interface Track {
  id: number;
  path: string;
  title: string | null;
  artist: string | null;
  album: string | null;
  genre: string | null;
  durationMs: number | null;
}
interface PlayerStatus {
  state: "stopped" | "playing" | "paused";
  index: number | null;
  path: string | null;
  positionSecs: number;
  durationSecs: number | null;
  volume: number;
  queueLen: number;
  error: string | null;
}
interface ScanProgress {
  phase: string;
  done: number;
  total: number;
}
interface ScanSummary {
  filesFound: number;
  added: number;
  updated: number;
  removed: number;
  failed: number;
  elapsedMs: number;
}

const ROW_H = 24;
const PAGE = 200;
const COLUMNS: { key: string; label: string }[] = [
  { key: "title", label: "Title" },
  { key: "artist", label: "Artist" },
  { key: "album", label: "Album" },
  { key: "duration", label: "Time" },
  { key: "genre", label: "Genre" },
];

const clock = (s: number) => Math.floor(s / 60) + ":" + String(Math.floor(s % 60)).padStart(2, "0");

function App() {
  const [settings, setSettings] = useState<Settings>({ audioDevice: null, libraryFolder: null });
  const [devices, setDevices] = useState<AudioDevice[]>([]);
  const [searchInput, setSearchInput] = useState("");
  const [search, setSearch] = useState("");
  const [sort, setSort] = useState("artist");
  const [desc, setDesc] = useState(false);
  const [count, setCount] = useState(0);
  const [reloadTick, setReloadTick] = useState(0);
  const [, setPageTick] = useState(0);
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<PlayerStatus | null>(null);

  const pages = useRef(new Map<number, Track[]>());
  const pending = useRef(new Set<number>());
  const gen = useRef(0);
  const scroller = useRef<HTMLDivElement>(null);

  const fail = (e: unknown) => setError(String(e));
  const run = (cmd: string, args?: Record<string, unknown>) =>
    invoke(cmd, args).then(() => setError(null)).catch(fail);

  // Startup: settings, devices, player status polling, scan events.
  useEffect(() => {
    invoke<Settings>("get_settings").then(setSettings).catch(fail);
    invoke<AudioDevice[]>("audio_devices").then(setDevices).catch(fail);
    const poll = () => invoke<PlayerStatus>("status").then(setStatus).catch(() => {});
    poll();
    const timer = setInterval(poll, 500);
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
      }),
      listen<string>("scan-error", (e) => {
        setProgress(null);
        setError(e.payload);
      }),
    ];
    return () => {
      clearInterval(timer);
      unlisten.forEach((u) => u.then((f) => f()));
    };
  }, []);

  // Debounce the search box.
  useEffect(() => {
    const t = setTimeout(() => setSearch(searchInput), 150);
    return () => clearTimeout(t);
  }, [searchInput]);

  // New query, sort or finished scan: drop cached pages and recount.
  useEffect(() => {
    gen.current += 1;
    const g = gen.current;
    pages.current.clear();
    pending.current.clear();
    invoke<number>("track_count", { search })
      .then((n) => g === gen.current && setCount(n))
      .catch(fail);
  }, [search, sort, desc, reloadTick]);

  const virt = useVirtualizer({
    count,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_H,
    overscan: 20,
  });
  const items = virt.getVirtualItems();
  const first = items.length ? items[0].index : 0;
  const last = items.length ? items[items.length - 1].index : 0;

  // Fetch the pages that the visible rows need.
  useEffect(() => {
    if (count === 0) return;
    const g = gen.current;
    for (let p = Math.floor(first / PAGE); p <= Math.floor(last / PAGE); p++) {
      if (pages.current.has(p) || pending.current.has(p)) continue;
      pending.current.add(p);
      invoke<Track[]>("track_page", { search, sort, desc, offset: p * PAGE, limit: PAGE })
        .then((rows) => {
          if (g !== gen.current) return;
          pages.current.set(p, rows);
          pending.current.delete(p);
          setPageTick((t) => t + 1);
        })
        .catch(fail);
    }
  }, [first, last, count, search, sort, desc]);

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
      })
      .catch(fail);
  };
  const sortBy = (key: string) => {
    if (key === sort) setDesc(!desc);
    else {
      setSort(key);
      setDesc(false);
    }
  };

  const pct = progress && progress.total > 0 ? (100 * progress.done) / progress.total : 0;

  return (
    <div className="app">
      <header className="toolbar">
        <button onClick={chooseFolder}>Choose folder…</button>
        <span className="folder" title={settings.libraryFolder ?? ""}>
          {settings.libraryFolder ?? "No library folder chosen"}
        </span>
        <button onClick={scan} disabled={!settings.libraryFolder || progress !== null}>
          Scan
        </button>
        <input
          className="search"
          type="search"
          placeholder="Search"
          value={searchInput}
          onChange={(e) => setSearchInput(e.target.value)}
        />
        <select value={settings.audioDevice ?? ""} onChange={(e) => chooseDevice(e.target.value)}>
          <option value="">Default output</option>
          {devices.map((d) => (
            <option key={d.name} value={d.name}>
              {d.name}
            </option>
          ))}
        </select>
      </header>

      {(progress || message || error) && (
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
          {error && <span className="error"> {error}</span>}
        </div>
      )}

      <div className="head row">
        {COLUMNS.map((c) => (
          <div key={c.key} className="cell sortable" onClick={() => sortBy(c.key)}>
            {c.label}
            {sort === c.key && (desc ? " ▼" : " ▲")}
          </div>
        ))}
      </div>
      <div className="table" ref={scroller}>
        <div style={{ height: virt.getTotalSize(), position: "relative" }}>
          {items.map((v) => {
            const t = pages.current.get(Math.floor(v.index / PAGE))?.[v.index % PAGE];
            const playing = t !== undefined && t.path === status?.path;
            return (
              <div
                key={v.key}
                className={"row body" + (playing ? " playing" : "")}
                style={{ position: "absolute", top: 0, left: 0, right: 0, height: ROW_H, transform: "translateY(" + v.start + "px)" }}
                onDoubleClick={() => run("play_from", { search, sort, desc, offset: v.index })}
              >
                <div className="cell">{t ? t.title : "…"}</div>
                <div className="cell">{t?.artist}</div>
                <div className="cell">{t?.album}</div>
                <div className="cell">{t?.durationMs != null ? clock(t.durationMs / 1000) : ""}</div>
                <div className="cell">{t?.genre}</div>
              </div>
            );
          })}
        </div>
        {count === 0 && <p className="empty">{search ? "No matches." : "No songs yet. Choose a folder and scan."}</p>}
      </div>

      <footer className="player">
        <button onClick={() => run("pause")}>Pause</button>
        <button onClick={() => run("resume")}>Resume</button>
        <button onClick={() => run("next")}>Next</button>
        <button onClick={() => run("stop")}>Stop</button>
        <span className="count">{count} songs</span>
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
          <input
            type="range"
            min={0}
            max={1}
            step={0.05}
            defaultValue={1}
            onChange={(e) => run("set_volume", { volume: Number(e.target.value) })}
          />
        </label>
      </footer>
    </div>
  );
}

export default App;
