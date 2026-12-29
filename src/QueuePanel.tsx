import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { clock } from "./TrackTable";
import type { PlayerStatus, QueueItem } from "./types";
import { HelpTip, helpTitle } from "./HelpTip";

interface Props {
  status: PlayerStatus | null;
  tick: number;
  onError: (e: unknown) => void;
  onClose: () => void;
}

/** Play queue ("Up Next"): current track, upcoming tracks, reorder, remove, clear. */
export function QueuePanel({ status, tick, onError, onClose }: Props) {
  const [items, setItems] = useState<QueueItem[]>([]);
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const [dropAt, setDropAt] = useState<number | null>(null);
  const current = status?.index ?? null;

  const load = () => invoke<QueueItem[]>("queue_list").then(setItems).catch(onError);
  useEffect(() => {
    load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tick, status?.path, status?.queueLen, status?.index]);

  const run = (cmd: string, args?: Record<string, unknown>) =>
    invoke(cmd, args)
      .then(load)
      .catch(onError);

  const dropMove = (to: number) => {
    if (dragFrom === null || dragFrom === to) {
      setDragFrom(null);
      setDropAt(null);
      return;
    }
    const from = dragFrom;
    setDragFrom(null);
    setDropAt(null);
    run("queue_move", { from, to });
  };

  return (
    <aside className="queue" aria-label="Play queue">
      <div className="queue-head">
        <strong>Up Next</strong>
        <span className="muted">{items.length} track{items.length === 1 ? "" : "s"}</span>
        <button type="button" onClick={() => run("queue_clear")} disabled={items.length === 0} title={helpTitle("queueClear")}>
          Clear
        </button>
        <HelpTip id="queueClear" />
        <button type="button" onClick={onClose} aria-label="Close queue">
          Close
        </button>
      </div>
      {items.length === 0 ? (
        <p className="empty">Nothing queued. Play a song, or use Play next / Add to queue.</p>
      ) : (
        <ol className="queue-list">
          {items.map((item) => {
            const title = item.title?.trim() || item.path.split(/[\\/]/).pop() || item.path;
            const playing = current === item.position;
            return (
              <li
                key={item.position + ":" + item.path}
                className={
                  "queue-row" +
                  (playing ? " playing" : "") +
                  (dropAt === item.position ? " drop-target" : "")
                }
                draggable
                onDragStart={() => setDragFrom(item.position)}
                onDragOver={(e) => {
                  e.preventDefault();
                  setDropAt(item.position);
                }}
                onDrop={(e) => {
                  e.preventDefault();
                  dropMove(item.position);
                }}
                onDragEnd={() => {
                  setDragFrom(null);
                  setDropAt(null);
                }}
                onDoubleClick={() => run("queue_jump", { position: item.position })}
              >
                <span className="queue-pos">{playing ? "▶" : item.position + 1}</span>
                <span className="queue-meta">
                  <span className="queue-title">{title}</span>
                  <span className="queue-artist">{item.artist?.trim() || "Unknown artist"}</span>
                </span>
                <span className="queue-time">
                  {item.durationMs != null ? clock(item.durationMs / 1000) : ""}
                </span>
                <button
                  type="button"
                  aria-label={"Remove " + title}
                  onClick={() => run("queue_remove", { position: item.position })}
                >
                  ×
                </button>
              </li>
            );
          })}
        </ol>
      )}
    </aside>
  );
}
