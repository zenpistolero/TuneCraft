import { useEffect, useRef, useState, type ChangeEvent, type PointerEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Stars } from "./Stars";
import { clock } from "./TrackTable";
import type { AudioDevice, PlayerStatus } from "./types";
import { nextTheme, themeLabel, type Theme } from "./theme";
import { HelpTip, helpTitle } from "./HelpTip";

export type LibraryView = "songs" | "albums" | "playlists";

interface Props {
  status: PlayerStatus | null;
  /** Bumps when covers change, so the current album art reloads. */
  artTick: number;
  devices: AudioDevice[];
  device: string | null;
  deviceMissing: boolean;
  search: string;
  view: LibraryView;
  onPrevious: () => void;
  onPlayPause: () => void;
  onNext: () => void;
  onShuffle: (on: boolean) => void;
  onRepeat: (mode: PlayerStatus["repeat"]) => void;
  onSeek: (secs: number) => void;
  onRate: (path: string, rating: number | null) => void;
  onVolume: (volume: number) => void;
  onDevice: (name: string) => void;
  onView: (view: LibraryView) => void;
  onSearch: (text: string) => void;
  onSettings: () => void;
  queueOpen: boolean;
  onQueue: () => void;
  onMini: () => void;
  theme: Theme;
  onTheme: (theme: Theme) => void;
  onHelp: () => void;
}

const REPEAT_NEXT: Record<PlayerStatus["repeat"], PlayerStatus["repeat"]> = {
  off: "all",
  all: "one",
  one: "off",
};

const REPEAT_LABEL: Record<PlayerStatus["repeat"], string> = {
  off: "Repeat off",
  all: "Repeat all",
  one: "Repeat one",
};

/** Album art for the playing track. Empty until the thumbnail arrives, so the bar does not jump. */
function NowArt({ path, tick }: { path: string | null; tick: number }) {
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
  return url ? (
    <img className="now-art" src={url} alt="" draggable={false} />
  ) : (
    <span className="now-art now-art-empty" aria-hidden="true" />
  );
}

/**
 * Remembers a value while the pointer is down so a polled status cannot drag the control
 * out from under the user. A keyboard change (no pointer) is sent immediately.
 */
function useScrub(live: number, onCommit: (n: number) => void) {
  const dragging = useRef(false);
  const [drag, setDrag] = useState<number | null>(null);
  return {
    value: drag ?? live,
    bind: {
      onPointerDown: (e: PointerEvent<HTMLInputElement>) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        dragging.current = true;
        setDrag(live);
      },
      onChange: (e: ChangeEvent<HTMLInputElement>) => {
        const n = Number(e.target.value);
        if (dragging.current) setDrag(n);
        else onCommit(n);
      },
      onPointerUp: (e: PointerEvent<HTMLInputElement>) => {
        if (!dragging.current) return;
        dragging.current = false;
        setDrag(null);
        onCommit(Number(e.currentTarget.value));
      },
    },
  };
}

/**
 * The main toolbar. It only lays out controls: every action is a callback into the Rust core,
 * so a skin can restyle these groups without taking on playback or library behavior.
 */
export function Toolbar({
  status,
  artTick,
  devices,
  device,
  deviceMissing,
  search,
  view,
  onPrevious,
  onPlayPause,
  onNext,
  onShuffle,
  onRepeat,
  onSeek,
  onRate,
  onVolume,
  onDevice,
  onView,
  onSearch,
  onSettings,
  queueOpen,
  onQueue,
  onMini,
  theme,
  onTheme,
  onHelp,
}: Props) {
  const state = status?.state ?? "stopped";
  const playing = state === "playing";
  const active = state !== "stopped" && !!status?.path;
  const path = active ? status?.path ?? null : null;
  const duration = status?.durationSecs ?? null;
  const position = status?.positionSecs ?? 0;
  const shuffle = status?.shuffle ?? false;
  const repeat = status?.repeat ?? "off";
  const volume = status?.volume ?? 1;
  const file = path ? path.split(/[\\/]/).pop() ?? "" : "";
  const title = path ? status?.title?.trim() || file : "Nothing playing";
  const artist = path ? status?.artist?.trim() || "Unknown artist" : "";

  const [stars, setStars] = useState<number | null>(status?.rating ?? null);
  useEffect(() => {
    setStars(status?.rating ?? null);
  }, [status?.path, status?.rating]);

  const remembered = useRef(1);
  if (volume > 0.001) remembered.current = volume;
  const muted = volume <= 0.001;

  const seek = useScrub(duration ? Math.min(position, duration) : 0, onSeek);
  const vol = useScrub(volume, onVolume);

  const cycleRepeat = () => onRepeat(REPEAT_NEXT[repeat]);

  return (
    <header className="toolbar" role="toolbar" aria-label="Playback">
      <div className="toolbar-group toolbar-transport">
        <button type="button" className="icon-btn" aria-label="Previous" title={helpTitle("previous")} disabled={!active} onClick={onPrevious}>
          <PrevIcon />
        </button>
        <HelpTip id="previous" />
        <button
          type="button"
          className="icon-btn play-btn"
          aria-label={playing ? "Pause" : "Play"}
          title={helpTitle("play")}
          disabled={!active}
          onClick={onPlayPause}
        >
          {playing ? <PauseIcon /> : <PlayIcon />}
        </button>
        <HelpTip id="play" />
        <button type="button" className="icon-btn" aria-label="Next" title={helpTitle("next")} disabled={!active} onClick={onNext}>
          <NextIcon />
        </button>
        <HelpTip id="next" />
        <button
          type="button"
          className="icon-btn"
          aria-label={shuffle ? "Shuffle on" : "Shuffle off"}
          title={helpTitle("shuffle")}
          aria-pressed={shuffle}
          data-mode={shuffle ? "on" : "off"}
          onClick={() => onShuffle(!shuffle)}
        >
          <ShuffleIcon />
        </button>
        <HelpTip id="shuffle" />
        <button
          type="button"
          className="icon-btn"
          aria-label={REPEAT_LABEL[repeat]}
          title={helpTitle("repeat")}
          aria-pressed={repeat !== "off"}
          data-mode={repeat}
          onClick={cycleRepeat}
        >
          <RepeatIcon />
        </button>
        <HelpTip id="repeat" />
      </div>

      <div className="toolbar-group toolbar-now">
        <NowArt path={path} tick={artTick} />
        <div className="now-meta">
          <span className="now-title" title={title}>
            {title}
          </span>
          <span className="now-artist" title={artist}>
            {artist}
          </span>
        </div>
        <div className="now-stars" title={helpTitle("rating")}>
          <Stars
            value={stars}
            disabled={!path}
            onChange={(rating) => {
              if (!path) return;
              setStars(rating);
              onRate(path, rating);
            }}
          />
          <HelpTip id="rating" />
        </div>
        <div className="now-seek">
          <span className="now-time">{clock(seek.value)}</span>
          <input
            type="range"
            aria-label="Seek"
            title={helpTitle("seek")}
            min={0}
            max={duration && duration > 0 ? duration : 0}
            step={0.1}
            value={duration ? seek.value : 0}
            disabled={!duration}
            {...seek.bind}
          />
          <HelpTip id="seek" />
          <span className="now-time">{duration ? clock(duration) : "0:00"}</span>
        </div>
      </div>

      <div className="toolbar-group toolbar-output">
        <button
          type="button"
          className="icon-btn"
          aria-label={muted ? "Unmute" : "Mute"}
          title={helpTitle("mute")}
          aria-pressed={muted}
          onClick={() => onVolume(muted ? remembered.current || 1 : 0)}
        >
          {muted ? <SpeakerOffIcon /> : <SpeakerIcon />}
        </button>
        <HelpTip id="mute" />
        <input
          className="volume"
          type="range"
          aria-label="Volume"
          title={helpTitle("volume")}
          min={0}
          max={1}
          step={0.01}
          value={vol.value}
          {...vol.bind}
        />
        <HelpTip id="volume" />
        <select
          className="device"
          aria-label="Audio output"
          title={helpTitle("device")}
          value={device ?? ""}
          onChange={(e) => onDevice(e.target.value)}
        >
          <option value="">Default output</option>
          {deviceMissing && device && <option value={device}>{device + " (not connected)"}</option>}
          {devices.map((d) => (
            <option key={d.name} value={d.name}>
              {(d.isHdmi ? "⚠ " : "") + d.name + (d.isHdmi ? " (HDMI / display)" : "")}
            </option>
          ))}
        </select>
        <HelpTip id="device" />
      </div>

      <div className="toolbar-group toolbar-nav">
        <div className="view-switch" role="tablist" aria-label="Library view">
          {(["songs", "albums", "playlists"] as const).map((id) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={view === id}
              title={helpTitle(id === "songs" ? "songsView" : id === "albums" ? "albumsView" : "playlistsView")}
              onClick={() => onView(id)}
            >
              {id === "songs" ? "Songs" : id === "albums" ? "Albums" : "Playlists"}
            </button>
          ))}
        </div>
        <HelpTip id="songsView" />
        <input
          className="toolbar-search"
          type="search"
          placeholder="Search"
          aria-label="Search"
          title={helpTitle("search")}
          value={search}
          onChange={(e) => onSearch(e.target.value)}
        />
        <HelpTip id="search" />
        <button type="button" aria-label="Play queue" title={helpTitle("queue")} aria-pressed={queueOpen} onClick={onQueue}>
          Queue
        </button>
        <HelpTip id="queue" />
        <button type="button" aria-label="Mini-player" title={helpTitle("mini")} onClick={onMini}>
          Mini
        </button>
        <HelpTip id="mini" />
        <button
          type="button"
          aria-label={themeLabel(theme)}
          title={helpTitle("theme")}
          onClick={() => onTheme(nextTheme(theme))}
        >
          {theme === "dark" ? "Dark" : theme === "light" ? "Light" : "Auto"}
        </button>
        <HelpTip id="theme" />
        <button type="button" className="icon-btn" aria-label="Settings" title={helpTitle("settings")} onClick={onSettings}>
          <GearIcon />
        </button>
        <HelpTip id="settings" />
        <button type="button" aria-label="Help" title={helpTitle("help")} onClick={onHelp}>
          ?
        </button>
        <HelpTip id="help" />
      </div>
    </header>
  );
}

function PrevIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path d="M3 2.5h1.6v11H3zM13.2 3.2v9.6L6.2 8z" fill="currentColor" />
    </svg>
  );
}
function PlayIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path d="M4.5 2.8v10.4L13.2 8z" fill="currentColor" />
    </svg>
  );
}
function PauseIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path d="M3.5 2.5h3.2v11H3.5zm5.8 0h3.2v11H9.3z" fill="currentColor" />
    </svg>
  );
}
function NextIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path d="M11.4 2.5H13v11h-1.6zM2.8 3.2L9.8 8l-7 4.8z" fill="currentColor" />
    </svg>
  );
}
function ShuffleIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path
        d="M2 4.5h2.4c.7 0 1.3.3 1.7.9L9.9 10c.3.4.7.6 1.2.6H14M12.4 9.2 14 10.6l-1.6 1.4M2 11.5h2.4c.7 0 1.3-.3 1.7-.9L9.9 6c.3-.4.7-.6 1.2-.6H14M12.4 3.6 14 5l-1.6 1.4"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.4"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}
function RepeatIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path
        d="M3.2 6.2V4.4h7.2M10.4 2.6 12.6 4.4 10.4 6.2M12.8 9.8v1.8H5.6M5.6 13.4 3.4 11.6 5.6 9.8"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.4"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}
function SpeakerIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path d="M2.5 6.2h2.2L8 3.6v8.8L4.7 9.8H2.5zM9.4 5.4a2.6 2.6 0 0 1 0 5.2v-1.3a1.3 1.3 0 0 0 0-2.6z" fill="currentColor" />
    </svg>
  );
}
function SpeakerOffIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path
        d="M2.5 6.2h2.2L8 3.6v8.8L4.7 9.8H2.5zm8.2-.6 1.2 1.2 1.2-1.2 1 1-1.2 1.2 1.2 1.2-1 1-1.2-1.2-1.2 1.2-1-1 1.2-1.2-1.2-1.2z"
        fill="currentColor"
      />
    </svg>
  );
}
function GearIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path
        d="M6.7 1.6h2.6l.3 1.6.9.4 1.5-.7 1.3 2.2-1.2 1.1v.8l1.2 1.1-1.3 2.2-1.5-.7-.9.4-.3 1.6H6.7l-.3-1.6-.9-.4-1.5.7L2.7 10l1.2-1.1v-.8L2.7 7l1.3-2.2 1.5.7.9-.4zM8 6.2A1.8 1.8 0 1 0 8 9.8 1.8 1.8 0 0 0 8 6.2z"
        fill="currentColor"
      />
    </svg>
  );
}
