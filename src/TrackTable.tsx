import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Stars } from "./Stars";
import type { PlayerStatus, PlaylistInfo, SortKey, Source, Track } from "./types";
import { HelpTip, helpTitle } from "./HelpTip";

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

export const clock = (s: number) => Math.floor(s / 60) + ":" + String(Math.floor(s % 60)).padStart(2, "0");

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

export interface TableProps {
  /** What to list. For the library the sort keys are kept here, so they are ignored in "base". */
  base: Source;
  reloadTick: number;
  status: PlayerStatus | null;
  playlists: PlaylistInfo[];
  /** Set when the list is a manual playlist, which allows removing and reordering. */
  manualId: number | null;
  onAdd: (playlistId: number, what: { paths: string[] } | { source: Source }) => void;
  onChanged: () => void;
  onError: (e: unknown) => void;
  /** Library roots that are currently unreachable; matching rows are marked offline. */
  offlineRoots?: string[];
  onEditTags?: (tracks: Track[]) => void;
  onPlayNext?: (paths: string[]) => void;
  onAddQueue?: (paths: string[]) => void;
  onSelect?: (track: Track | null) => void;
}

export function TrackTable({ base, reloadTick, status, playlists, manualId, onAdd, onChanged, onError, offlineRoots = [], onEditTags, onPlayNext, onAddQueue, onSelect }: TableProps) {
  const [columns, setColumns] = useState<string[]>(() =>
    load("tc.columns", DEFAULT_COLUMNS, (v) => Array.isArray(v) && v.length > 0 && v.every((k) => colKeys.has(k))),
  );
  const [sorts, setSorts] = useState<SortKey[]>(() =>
    load("tc.sorts", DEFAULT_SORTS, (v) => Array.isArray(v) && v.length > 0 && v.every((s) => colKeys.has(s?.key))),
  );
  const [count, setCount] = useState(0);
  const [tick, setTick] = useState(0);
  const [, setPageTick] = useState(0);
  const [selected, setSelected] = useState<number | null>(null);
  const [picked, setPicked] = useState<Set<number>>(new Set());
  const [editing, setEditing] = useState<{ path: string; slot: number; text: string } | null>(null);
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const [dropAt, setDropAt] = useState<number | null>(null);

  const pages = useRef(new Map<number, Track[]>());
  const pending = useRef(new Set<number>());
  const gen = useRef(0);
  const scroller = useRef<HTMLDivElement>(null);

  const sortable = base.kind === "library";
  const source: Source = base.kind === "library" ? { ...base, sorts } : base;
  const sourceKey = JSON.stringify(source);
  const shown = columns.map((k) => COLS.find((c) => c.key === k)!).filter(Boolean);
  const template = shown.map((c) => c.width).join(" ");
  const manual = playlists.filter((p) => !p.smart);

  useEffect(() => localStorage.setItem("tc.columns", JSON.stringify(columns)), [columns]);
  useEffect(() => localStorage.setItem("tc.sorts", JSON.stringify(sorts)), [sorts]);

  const rowAt = (i: number | null) => (i === null ? undefined : pages.current.get(Math.floor(i / PAGE))?.[i % PAGE]);
  const reload = () => setTick((t) => t + 1);

  // New list, sort or finished scan: drop cached pages and recount.
  useEffect(() => {
    gen.current += 1;
    const g = gen.current;
    pages.current.clear();
    pending.current.clear();
    invoke<number>("source_count", { source })
      .then((n) => g === gen.current && setCount(n))
      .catch(onError);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sourceKey, reloadTick, tick]);

  useEffect(() => {
    setSelected(null);
    setPicked(new Set());
    setEditing(null);
  }, [sourceKey]);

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
      invoke<Track[]>("source_page", { source, offset: p * PAGE, limit: PAGE })
        .then((rows) => {
          if (g !== gen.current) return;
          pages.current.set(p, rows);
          pending.current.delete(p);
          setPageTick((t) => t + 1);
        })
        .catch(onError);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [first, last, count, sourceKey, reloadTick, tick]);

  // Click sorts by one column; shift-click adds it as another sort key (or flips it).
  const sortBy = (key: string, shift: boolean) => {
    if (!sortable) return;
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

  const run = (cmd: string, args?: Record<string, unknown>) => invoke(cmd, args).catch(onError);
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

  const sel = rowAt(selected);
  const pickedTracks = () =>
    [...picked]
      .sort((a, b) => a - b)
      .map((i) => rowAt(i))
      .filter((t): t is Track => !!t);
  const clickRow = (index: number, e: { shiftKey: boolean; metaKey: boolean; ctrlKey: boolean }) => {
    if (e.shiftKey && selected !== null) {
      const from = Math.min(selected, index);
      const to = Math.max(selected, index);
      const next = new Set<number>();
      for (let i = from; i <= to; i++) next.add(i);
      setPicked(next);
      setSelected(index);
      return;
    }
    if (e.metaKey || e.ctrlKey) {
      const next = new Set(picked);
      if (next.has(index)) next.delete(index);
      else next.add(index);
      setPicked(next);
      setSelected(index);
      return;
    }
    setPicked(new Set([index]));
    setSelected(selected === index && picked.size === 1 ? null : index);
    if (selected === index && picked.size === 1) setPicked(new Set());
    onSelect?.(rowAt(index) ?? null);
  };
  const removeSelected = () => {
    if (manualId === null || sel?.position == null) return;
    invoke("playlist_remove", { id: manualId, positions: [sel.position] })
      .then(() => {
        setSelected(null);
        reload();
        onChanged();
      })
      .catch(onError);
  };
  const moveSelected = (dir: -1 | 1) => {
    if (manualId === null || selected === null) return;
    const other = rowAt(selected + dir);
    if (sel?.position == null || other?.position == null) return;
    invoke("playlist_move", { id: manualId, from: sel.position, to: other.position })
      .then(() => {
        setSelected(selected + dir);
        reload();
      })
      .catch(onError);
  };
  const dropMove = (toIndex: number) => {
    if (manualId === null || dragFrom === null) return;
    const fromRow = rowAt(dragFrom);
    const toRow = rowAt(toIndex);
    setDragFrom(null);
    setDropAt(null);
    if (fromRow?.position == null || toRow?.position == null || fromRow.position === toRow.position) return;
    invoke("playlist_move", { id: manualId, from: fromRow.position, to: toRow.position })
      .then(() => {
        setSelected(toIndex);
        reload();
      })
      .catch(onError);
  };
  const isOffline = (path: string) =>
    offlineRoots.some((root) => {
      const n = (s: string) => s.replace(/\\/g, "/").replace(/\/$/, "");
      const p = n(path);
      const r = n(root);
      return p === r || p.startsWith(r + "/");
    });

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
        if (c.key === "title" && t) {
          const mark = t.source === "suno" ? (t.downloaded ? "⬇ " : "☁ ") : "";
          return mark + (v ?? "");
        }
        return v ?? "";
    }
  };

  const addTo = (value: string, what: { paths: string[] } | { source: Source }) => {
    const id = Number(value);
    if (id) onAdd(id, what);
  };

  return (
    <>
      <div className="tablebar">
        <span className="count">{count} songs</span>
        <details className="chooser">
          <summary title={helpTitle("columns")}>Columns</summary>
          <div className="menu">
            {COLS.map((c) => (
              <label key={c.key}>
                <input type="checkbox" checked={columns.includes(c.key)} onChange={() => toggleColumn(c.key)} />
                {c.label}
              </label>
            ))}
          </div>
        </details>
        <HelpTip id="columns" />
        <button
          disabled={!onEditTags || picked.size === 0}
          title={helpTitle("editTags")}
          onClick={() => onEditTags && onEditTags(pickedTracks())}
        >
          Edit Tags…
        </button>
        <HelpTip id="editTags" />
        <button
          type="button"
          disabled={picked.size === 0}
          title={helpTitle("playNext")}
          onClick={() => onPlayNext?.(pickedTracks().map((t) => t.path))}
        >
          Play next
        </button>
        <HelpTip id="playNext" />
        <button
          type="button"
          disabled={picked.size === 0}
          title={helpTitle("addQueue")}
          onClick={() => onAddQueue?.(pickedTracks().map((t) => t.path))}
        >
          Add to queue
        </button>
        <HelpTip id="addQueue" />
        <button
          type="button"
          disabled={picked.size === 0}
          title={helpTitle("hide")}
          onClick={() => {
            const rows = pickedTracks();
            Promise.all(rows.map((t) => invoke("set_hidden", { path: t.path, hidden: !t.hidden })))
              .then(() => {
                reload();
                onChanged();
              })
              .catch(onError);
          }}
        >
          Hide / Unhide
        </button>
        <HelpTip id="hide" />
        <select
          value=""
          disabled={picked.size === 0 || manual.length === 0}
          onChange={(e) => {
            const paths = pickedTracks().map((t) => t.path);
            if (paths.length) addTo(e.target.value, { paths });
          }}
        >
          <option value="">{manual.length === 0 ? "No playlists yet" : "Add selected to…"}</option>
          {manual.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
        <select value="" disabled={count === 0 || manual.length === 0} onChange={(e) => addTo(e.target.value, { source })}>
          <option value="">{"Add all " + count + " to…"}</option>
          {manual.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
        {manualId !== null && (
          <>
            <button disabled={sel?.position == null} onClick={removeSelected}>
              Remove
            </button>
            <button disabled={sel?.position == null || selected === 0} onClick={() => moveSelected(-1)} title="Move up">
              ▲
            </button>
            <button disabled={sel?.position == null || selected === count - 1} onClick={() => moveSelected(1)} title="Move down">
              ▼
            </button>
          </>
        )}
      </div>
      <div className="head row" style={{ gridTemplateColumns: template }} title={sortable ? "Click to sort; shift-click to add a sort column" : undefined}>
        {shown.map((c) => {
          const i = sortable ? sorts.findIndex((s) => s.key === c.key) : -1;
          return (
            <div
              key={c.key}
              className={"cell" + (sortable ? " sortable" : "")}
              title={c.label + (sortable ? ". Click to sort; Shift-click to add a sort column." : "")}
              onClick={(e) => sortBy(c.key, e.shiftKey)}
            >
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
            const offline = t !== undefined && isOffline(t.path);
            return (
              <div
                key={v.key}
                className={
                  "row body" +
                  (playing ? " playing" : "") +
                  (picked.has(v.index) || selected === v.index ? " selected" : "") +
                  (offline ? " offline" : "") +
                  (dropAt === v.index ? " drop-target" : "")
                }
                style={{
                  gridTemplateColumns: template,
                  position: "absolute",
                  top: 0,
                  left: 0,
                  right: 0,
                  height: ROW_H,
                  transform: "translateY(" + v.start + "px)",
                }}
                draggable={manualId !== null && t !== undefined}
                onDragStart={() => setDragFrom(v.index)}
                onDragOver={(e) => {
                  if (manualId === null) return;
                  e.preventDefault();
                  setDropAt(v.index);
                }}
                onDrop={(e) => {
                  e.preventDefault();
                  dropMove(v.index);
                }}
                onDragEnd={() => {
                  setDragFrom(null);
                  setDropAt(null);
                }}
                onClick={(e) => clickRow(v.index, e)}
                onDoubleClick={() => run("source_play", { source, offset: v.index })}
                onContextMenu={(e) => {
                  e.preventDefault();
                  if (!t) return;
                  setSelected(v.index);
                }}
                title={offline ? "This file is on an offline drive" : undefined}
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
        {count === 0 && (
          <p className="empty">
            {base.kind === "library"
              ? base.search
                ? "No matches."
                : "No songs yet. Choose a folder and scan."
              : base.kind === "playlist"
                ? "Nothing in this playlist."
                : "No tracks."}
          </p>
        )}
      </div>
    </>
  );
}
