import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { AlbumRow } from "./types";

const TILE_W = 176;
const TILE_H = 226;
const PAGE = 120;
const MAX_CACHED = 800;
const MAX_PARALLEL = 4;

// Thumbnails are made by the backend on first request. Results (a blob URL, or null for "no art")
// are cached here, and requests run a few at a time so scrolling stays smooth.
const cache = new Map<string, string | null>();
const waiting: (() => void)[] = [];
let running = 0;

function pump() {
  while (running < MAX_PARALLEL && waiting.length > 0) {
    running += 1;
    waiting.shift()!();
  }
}

function fetchThumb(key: string, albumArtist: string, album: string, alive: () => boolean): Promise<string | null | undefined> {
  return new Promise((resolve) => {
    waiting.push(() => {
      if (!alive()) {
        running -= 1;
        resolve(undefined);
        pump();
        return;
      }
      invoke<ArrayBuffer>("album_thumb", { albumArtist, album })
        .then((buf) => {
          const url = buf.byteLength > 0 ? URL.createObjectURL(new Blob([buf], { type: "image/jpeg" })) : null;
          cache.set(key, url);
          if (cache.size > MAX_CACHED) {
            const oldest = cache.keys().next().value as string;
            const old = cache.get(oldest);
            if (old) URL.revokeObjectURL(old);
            cache.delete(oldest);
          }
          resolve(url);
        })
        .catch(() => resolve(null))
        .finally(() => {
          running -= 1;
          pump();
        });
    });
    pump();
  });
}

/** Forget "no art" results so albums that just got a cover are asked for again. */
export function forgetMissingThumbs() {
  for (const [k, v] of cache) if (v === null) cache.delete(k);
}

function Thumb({ albumArtist, album, tick }: { albumArtist: string; album: string; tick: number }) {
  const key = albumArtist + "\u0001" + album;
  const [url, setUrl] = useState<string | null | undefined>(cache.get(key));
  useEffect(() => {
    if (cache.has(key)) {
      setUrl(cache.get(key));
      return;
    }
    setUrl(undefined);
    let alive = true;
    fetchThumb(key, albumArtist, album, () => alive).then((u) => alive && u !== undefined && setUrl(u));
    return () => {
      alive = false;
    };
  }, [key, albumArtist, album, tick]);
  return url ? <img className="art" src={url} alt="" draggable={false} /> : <div className="art noart">{url === null ? "♪" : ""}</div>;
}

export function AlbumGrid({
  search,
  sort,
  reloadTick,
  onOpen,
  onError,
}: {
  search: string;
  sort: string;
  reloadTick: number;
  onOpen: (a: AlbumRow) => void;
  onError: (e: unknown) => void;
}) {
  const [count, setCount] = useState(0);
  const [width, setWidth] = useState(800);
  const [, setTick] = useState(0);
  const scroller = useRef<HTMLDivElement>(null);
  const pages = useRef(new Map<number, AlbumRow[]>());
  const pending = useRef(new Set<number>());
  const gen = useRef(0);

  const cols = Math.max(1, Math.floor(width / TILE_W));
  const rows = Math.ceil(count / cols);
  const queryKey = search + "\u0001" + sort + "\u0001" + reloadTick;

  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth - 16));
    ro.observe(el);
    setWidth(el.clientWidth - 16);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    gen.current += 1;
    const g = gen.current;
    pages.current.clear();
    pending.current.clear();
    invoke<number>("album_count", { search })
      .then((n) => g === gen.current && setCount(n))
      .catch(onError);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [queryKey]);

  const virt = useVirtualizer({
    count: rows,
    getScrollElement: () => scroller.current,
    estimateSize: () => TILE_H,
    overscan: 3,
  });
  const items = virt.getVirtualItems();
  const firstAlbum = items.length ? items[0].index * cols : 0;
  const lastAlbum = items.length ? (items[items.length - 1].index + 1) * cols - 1 : 0;

  useEffect(() => {
    if (count === 0) return;
    const g = gen.current;
    for (let p = Math.floor(firstAlbum / PAGE); p <= Math.floor(lastAlbum / PAGE); p++) {
      if (pages.current.has(p) || pending.current.has(p)) continue;
      pending.current.add(p);
      invoke<AlbumRow[]>("albums", { search, sort, offset: p * PAGE, limit: PAGE })
        .then((r) => {
          if (g !== gen.current) return;
          pages.current.set(p, r);
          pending.current.delete(p);
          setTick((t) => t + 1);
        })
        .catch(onError);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [firstAlbum, lastAlbum, count, queryKey]);

  return (
    <div className="grid" ref={scroller}>
      <div style={{ height: virt.getTotalSize(), position: "relative" }}>
        {items.map((v) => (
          <div
            key={v.key}
            className="gridrow"
            style={{ position: "absolute", top: 0, left: 0, right: 0, height: TILE_H, transform: "translateY(" + v.start + "px)" }}
          >
            {Array.from({ length: cols }, (_, c) => {
              const i = v.index * cols + c;
              if (i >= count) return null;
              const a = pages.current.get(Math.floor(i / PAGE))?.[i % PAGE];
              if (!a) return <div key={c} className="tile" />;
              return (
                <div key={c} className="tile" onClick={() => onOpen(a)} title={a.album + " — " + (a.albumArtist || "Unknown Artist")}>
                  <Thumb albumArtist={a.albumArtist} album={a.album} tick={reloadTick} />
                  <div className="t1">{a.album}</div>
                  <div className="t2">
                    {(a.albumArtist || "Unknown Artist") + (a.year ? " · " + a.year : "")}
                  </div>
                </div>
              );
            })}
          </div>
        ))}
      </div>
      {count === 0 && <p className="empty">{search ? "No matching albums." : "No albums yet. Choose a folder and scan."}</p>}
    </div>
  );
}
