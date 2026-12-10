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
  albumArtist: string | null;
  album: string | null;
  genre: string | null;
  composer: string | null;
  comment: string | null;
  grouping: string | null;
  year: number | null;
  trackNo: number | null;
  discNo: number | null;
  bpm: number | null;
  durationMs: number | null;
  bitrate: number | null;
  sampleRate: number | null;
  bitDepth: number | null;
  channels: number | null;
  codec: string | null;
  size: number;
  mtime: number;
  rating: number | null;
  favorite: boolean;
  playCount: number;
  skipCount: number;
  lastPlayed: number | null;
  custom1: string | null;
  custom2: string | null;
  custom3: string | null;
  custom4: string | null;
  dateAdded: number | null;
}
interface PlayerStatus {
  state: "stopped" | "playing" | "paused";
  path: string | null;
  positionSecs: number;
  durationSecs: number | null;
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
interface SortKey {
  key: string;
  desc: boolean;
}

type Kind = "text" | "num" | "time" | "date" | "size" | "stars" | "heart" | "custom";
interface Col {
  key: string; // also the sort key understood by Rust
  label: string;
  field: keyof Track;
  kind: Kind;
  width: string;
}

const COLS: Col[] = [
  { key: "title", label: "Title", field: "title", kind: "text", width: "minmax(80px,2fr)" },
  { key: "artist", label: "Artist", field: "artist", kind: "text", width: "minmax(80px,1.5fr)" },
  { key: "album_artist", label: "Album Artist", field: "albumArtist", kind: "text", width: "minmax(80px,1.2fr)" },
  { key: "album", label: "Album", field: "album", kind: "text", width: "minmax(80px,1.5fr)" },
  { key: "genre", label: "Genre", field: "genre", kind: "text", width: "minmax(60px,1fr)" },
  { key: "composer", label: "Composer", field: "composer", kind: "text", width: "minmax(60px,1fr)" },
  { key: "grouping", label: "Grouping", field: "grouping", kind: "text", width: "minmax(60px,1fr)" },
  { key: "comment", label: "Comment", field: "comment", kind: "text", width: "minmax(60px,1fr)" },
  { key: "year", label: "Year", field: "year", kind: "num", width: "56px" },
  { key: "track_no", label: "Track", field: "trackNo", kind: "num", width: "52px" },
  { key: "disc_no", label: "Disc", field: "discNo", kind: "num", width: "48px" },
  { key: "bpm", label: "BPM", field: "bpm", kind: "num", width: "52px" },
  { key: "duration", label: "Time", field: "durationMs", kind: "time", width: "60px" },
  { key: "rating", label: "Rating", field: "rating", kind: "stars", width: "96px" },
  { key: "favorite", label: "♥", field: "favorite", kind: "heart", width: "36px" },
  { key: "play_count", label: "Plays", field: "playCount", kind: "num", width: "52px" },
  { key: "skip_count", label: "Skips", field: "skipCount", kind: "num", width: "52px" },
  { key: "last_played", label: "Last Played", field: "lastPlayed", kind: "date", width: "92px" },
  { key: "date_added", label: "Date Added", field: "dateAdded", kind: "date", width: "92px" },
  { key: "mtime", label: "Modified", field: "mtime", kind: "date", width: "92px" },
  { key: "codec", label: "Kind", field: "codec", kind: "text", width: "64px" },
  { key: "bitrate", label: "Bitrate", field: "bitrate", kind: "num", width: "60px" },
  { key: "sample_rate", label: "Sample Rate", field: "sampleRate", kind: "num", width: "84px" },
  { key: "bit_depth", label: "Bit Depth", field: "bitDepth", kind: "num", width: "70px" },
  { key: "channels", label: "Channels", field: "channels", kind: "num", width: "70px" },
  { key: "size", label: "Size", field: "size", kind: "size", width: "70px" },
  { key: "custom1", label: "Custom 1", field: "custom1", kind: "custom", width: "minmax(60px,1fr)" },
  { key: "custom2", label: "Custom 2", field: "custom2", kind: "custom", width: "minmax(60px,1fr)" },
  { key: "custom3", label: "Custom 3", field: "custom3", kind: "custom", width: "minmax(60px,1fr)" },
  { key: "custom4", label: "Custom 4", field: "custom4", kind: "custom", width: "minmax(60px,1fr)" },
  { key: "path", label: "Location", field: "path", kind: "text", width: "minmax(80px,2fr)" },
];
const DEFAULT_COLUMNS = ["title", "artist", "album", "duration", "genre", "rating", "favorite"];
const DEFAULT_SORTS: SortKey[] = [{ key: "artist", desc: false }];

const ROW_H = 24;
const PAGE = 200;

const clock = (s: number) => Math.floor(s / 60) + ":" + String(Math.floor(s % 60)).padStart(2, "0");

// Settings that only matter to the UI are kept in the webview's local storage.
function load<T>(name: string, fallback: T, valid: (v: unknown) => boolean): T {
  try {
    const v = JSON.parse(localStorage.getItem(name) ?? "null");
    return valid(v) ? (v as T) : fallback;
  } catch {
    return fallback;
  }
}
const colKeys = new Set(COLS.map((c) => c.key));

function Stars({ value, onChange }: { value: number | null; onChange: (v: number | null) => void }) {
  const v = value ?? 0;
  const pick = (i: number, e: React.MouseEvent<HTMLSpanElement>) => {
    e.stopPropagation();
    const r = e.currentTarget.getBoundingClientRect();
    const half = e.clientX - r.left < r.width / 2;
    const next = i * 20 - (half ? 10 : 0);
    onChange(next === v ? null : next);
  };
  return (
    <span className="stars" onDoubleClick={(e) => e.stopPropagation()}>
      {[1, 2, 3, 4, 5].map((i) => (
        <span
          key={i}
          className={"star " + (v >= i * 20 ? "full" : v >= i * 20 - 10 ? "half" : "empty")}
          onClick={(e) => pick(i, e)}
        >
          ★
        </span>
      ))}
    </span>
  );
}

function App() {
  const [settings, setSettings] = useState<Settings>({ audioDevice: null, libraryFolder: null });
  const [devices, setDevices] = useState<AudioDevice[]>([]);
  const [searchInput, setSearchInput] = useState("");
  const [search, setSearch] = useState("");
  const [columns, setColumns] = useState<string[]>(() =>
    load("tc.columns", DEFAULT_COLUMNS, (v) => Array.isArray(v) && v.length > 0 && v.every((k) => colKeys.has(k))),
  );
  const [sorts, setSorts] = useState<SortKey[]>(() =>
    load("tc.sorts", DEFAULT_SORTS, (v) => Array.isArray(v) && v.length > 0 && v.every((s) => colKeys.has(s?.key))),
  );
  const [count, setCount] = useState(0);
  const [reloadTick, setReloadTick] = useState(0);
  const [, setPageTick] = useState(0);
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<PlayerStatus | null>(null);
  const [editing, setEditing] = useState<{ path: string; slot: number; text: string } | null>(null);

  const pages = useRef(new Map<number, Track[]>());
  const pending = useRef(new Set<number>());
  const gen = useRef(0);
  const scroller = useRef<HTMLDivElement>(null);

  const fail = (e: unknown) => setError(String(e));
  const run = (cmd: string, args?: Record<string, unknown>) =>
    invoke(cmd, args).then(() => setError(null)).catch(fail);
  const sortsKey = JSON.stringify(sorts);
  const shown = columns.map((k) => COLS.find((c) => c.key === k)!).filter(Boolean);
  const template = shown.map((c) => c.width).join(" ");

  useEffect(() => localStorage.setItem("tc.columns", JSON.stringify(columns)), [columns]);
  useEffect(() => localStorage.setItem("tc.sorts", sortsKey), [sortsKey]);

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
  }, [search, sortsKey, reloadTick]);

  const virt = useVirtualizer({
    count,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_H,
    overscan: 20,
  });
  const items = virt.getVirtualItems();
  const first = items.length ? items[0].index : 0;
  const last = items.length ? items[items.length - 1].index : 0;

  useEffect(() => {
    if (count === 0) return;
    const g = gen.current;
    for (let p = Math.floor(first / PAGE); p <= Math.floor(last / PAGE); p++) {
      if (pages.current.has(p) || pending.current.has(p)) continue;
      pending.current.add(p);
      invoke<Track[]>("track_page", { search, sorts, offset: p * PAGE, limit: PAGE })
        .then((rows) => {
          if (g !== gen.current) return;
          pages.current.set(p, rows);
          pending.current.delete(p);
          setPageTick((t) => t + 1);
        })
        .catch(fail);
    }
  }, [first, last, count, search, sortsKey]);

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

  // Click sorts by one column; shift-click adds it as another sort key (or flips it).
  const sortBy = (key: string, shift: boolean) => {
    const i = sorts.findIndex((s) => s.key === key);
    if (shift) {
      setSorts(i >= 0 ? sorts.map((s, j) => (j === i ? { ...s, desc: !s.desc } : s)) : [...sorts, { key, desc: false }]);
    } else if (sorts.length === 1 && i === 0) {
      setSorts([{ key, desc: !sorts[0].desc }]);
    } else {
      setSorts([{ key, desc: false }]);
    }
  };
  const toggleColumn = (key: string) =>
    setColumns(columns.includes(key) ? columns.filter((k) => k !== key) : [...columns, key]);

  // Optimistic edit of a cached row, then save it.
  const edit = (t: Track, patch: Partial<Track>, cmd: string, args: Record<string, unknown>) => {
    Object.assign(t, patch);
    setPageTick((n) => n + 1);
    run(cmd, { path: t.path, ...args });
  };
  const commitCustom = (t: Track | undefined) => {
    if (editing && t) {
      const value = editing.text.trim() === "" ? null : editing.text.trim();
      edit(t, { [("custom" + editing.slot) as keyof Track]: value } as Partial<Track>, "set_custom", { slot: editing.slot, value });
    }
    setEditing(null);
  };

  const cell = (c: Col, t: Track | undefined) => {
    if (!t) return null;
    const v = t[c.field];
    switch (c.kind) {
      case "stars":
        return <Stars value={t.rating} onChange={(r) => edit(t, { rating: r }, "set_rating", { rating: r })} />;
      case "heart":
        return (
          <span
            className={"heart" + (t.favorite ? " on" : "")}
            onClick={(e) => {
              e.stopPropagation();
              edit(t, { favorite: !t.favorite }, "set_favorite", { favorite: !t.favorite });
            }}
            onDoubleClick={(e) => e.stopPropagation()}
          >
            {t.favorite ? "♥" : "♡"}
          </span>
        );
      case "time":
        return v != null ? clock(Number(v) / 1000) : "";
      case "date":
        return v ? new Date(Number(v)).toISOString().slice(0, 10) : "";
      case "size":
        return (Number(v) / 1048576).toFixed(1) + " MB";
      case "num":
        return v ?? "";
      case "custom": {
        const slot = Number(c.key.slice(-1));
        if (editing && editing.path === t.path && editing.slot === slot) {
          return (
            <input
              autoFocus
              className="inline"
              value={editing.text}
              onChange={(e) => setEditing({ ...editing, text: e.target.value })}
              onBlur={() => commitCustom(t)}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitCustom(t);
                if (e.key === "Escape") setEditing(null);
              }}
              onDoubleClick={(e) => e.stopPropagation()}
            />
          );
        }
        return (
          <span
            className="editable"
            title="Click to edit"
            onClick={(e) => {
              e.stopPropagation();
              setEditing({ path: t.path, slot, text: String(v ?? "") });
            }}
          >
            {v ?? "\u00a0"}
          </span>
        );
      }
      default:
        return v ?? "";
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
        <input className="search" type="search" placeholder="Search" value={searchInput} onChange={(e) => setSearchInput(e.target.value)} />
        <details className="chooser">
          <summary>Columns</summary>
          <div className="menu">
            {COLS.map((c) => (
              <label key={c.key}>
                <input type="checkbox" checked={columns.includes(c.key)} onChange={() => toggleColumn(c.key)} />
                {c.label}
              </label>
            ))}
          </div>
        </details>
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

      <div className="head row" style={{ gridTemplateColumns: template }} title="Click to sort; shift-click to add a sort column">
        {shown.map((c) => {
          const i = sorts.findIndex((s) => s.key === c.key);
          return (
            <div key={c.key} className="cell sortable" onClick={(e) => sortBy(c.key, e.shiftKey)}>
              {c.label}
              {i >= 0 && (sorts[i].desc ? " ▼" : " ▲") + (sorts.length > 1 ? i + 1 : "")}
            </div>
          );
        })}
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
                style={{
                  gridTemplateColumns: template,
                  position: "absolute",
                  top: 0,
                  left: 0,
                  right: 0,
                  height: ROW_H,
                  transform: "translateY(" + v.start + "px)",
                }}
                onDoubleClick={() => run("play_from", { search, sorts, offset: v.index })}
              >
                {shown.map((c) => (
                  <div key={c.key} className={"cell " + c.kind}>
                    {cell(c, t)}
                  </div>
                ))}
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
          <input type="range" min={0} max={1} step={0.05} defaultValue={1} onChange={(e) => run("set_volume", { volume: Number(e.target.value) })} />
        </label>
      </footer>
    </div>
  );
}

export default App;
