import { useEffect, useRef, useState, type ChangeEvent, type PointerEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { clock } from "./TrackTable";
import type { PlayerStatus } from "./types";
import { HelpTip, helpTitle } from "./HelpTip";

interface Props {
  status: PlayerStatus | null;
  artTick: number;
  alwaysOnTop: boolean;
  onAlwaysOnTop: (on: boolean) => void;
  onPrevious: () => void;
  onPlayPause: () => void;
  onNext: () => void;
  onSeek: (secs: number) => void;
  onVolume: (volume: number) => void;
  onRestore: () => void;
}

function Art({ path, tick }: { path: string | null; tick: number }) {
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
  return url ? <img className="mini-art" src={url} alt="" /> : <span className="mini-art mini-art-empty" />;
}

/** Compact always-available player: art, title, transport, seek, volume. */
export function MiniPlayer({
  status,
  artTick,
  alwaysOnTop,
  onAlwaysOnTop,
  onPrevious,
  onPlayPause,
  onNext,
  onSeek,
  onVolume,
  onRestore,
}: Props) {
  const path = status?.path ?? null;
  const playing = status?.state === "playing";
  const duration = status?.durationSecs ?? null;
  const position = status?.positionSecs ?? 0;
  const volume = status?.volume ?? 1;
  const file = path ? path.split(/[\\/]/).pop() ?? "" : "";
  const title = path ? status?.title?.trim() || file : "Nothing playing";
  const artist = path ? status?.artist?.trim() || "Unknown artist" : "";
  const dragging = useRef(false);
  const [drag, setDrag] = useState<number | null>(null);
  const seekValue = drag ?? (duration ? Math.min(position, duration) : 0);

  return (
    <div className="mini">
      <Art path={path} tick={artTick} />
      <div className="mini-body">
        <div className="mini-meta">
          <span className="now-title">{title}</span>
          <span className="now-artist">{artist}</span>
        </div>
        <div className="mini-transport">
          <button type="button" onClick={onPrevious} disabled={!path} aria-label="Previous" title={helpTitle("previous")}>
            ⏮
          </button>
          <button type="button" onClick={onPlayPause} disabled={!path} aria-label={playing ? "Pause" : "Play"} title={helpTitle("play")}>
            {playing ? "⏸" : "▶"}
          </button>
          <button type="button" onClick={onNext} disabled={!path} aria-label="Next" title={helpTitle("next")}>
            ⏭
          </button>
          <HelpTip id="play" />
        </div>
        <div className="now-seek">
          <span className="now-time">{clock(seekValue)}</span>
          <input
            type="range"
            aria-label="Seek"
            title={helpTitle("seek")}
            min={0}
            max={duration && duration > 0 ? duration : 0}
            step={0.1}
            value={duration ? seekValue : 0}
            disabled={!duration}
            onPointerDown={(e: PointerEvent<HTMLInputElement>) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              dragging.current = true;
              setDrag(seekValue);
            }}
            onChange={(e: ChangeEvent<HTMLInputElement>) => {
              const n = Number(e.target.value);
              if (dragging.current) setDrag(n);
              else onSeek(n);
            }}
            onPointerUp={(e: PointerEvent<HTMLInputElement>) => {
              if (!dragging.current) return;
              dragging.current = false;
              setDrag(null);
              onSeek(Number(e.currentTarget.value));
            }}
          />
          <span className="now-time">{duration ? clock(duration) : "0:00"}</span>
        </div>
        <div className="mini-foot">
          <input
            className="volume"
            type="range"
            aria-label="Volume"
            title={helpTitle("volume")}
            min={0}
            max={1}
            step={0.01}
            value={volume}
            onChange={(e) => onVolume(Number(e.target.value))}
          />
          <label className="check">
            <input type="checkbox" checked={alwaysOnTop} onChange={(e) => onAlwaysOnTop(e.target.checked)} />
            Always on top
          </label>
          <HelpTip id="alwaysOnTop" />
          <button type="button" onClick={onRestore} title={helpTitle("mini")}>
            Full window
          </button>
        </div>
      </div>
    </div>
  );
}
