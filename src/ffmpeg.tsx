import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { FfmpegProgress, FfmpegStatus } from "./types";

export const mb = (bytes: number) => (bytes / 1e6).toFixed(bytes >= 1e8 ? 0 : 1) + " MB";

/** FFmpeg status plus the download progress; refreshes itself when a download ends. */
export function useFfmpeg() {
  const [status, setStatus] = useState<FfmpegStatus | null>(null);
  const [progress, setProgress] = useState<FfmpegProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const refresh = () => invoke<FfmpegStatus>("ffmpeg_status").then(setStatus).catch((e) => setError(String(e)));

  useEffect(() => {
    refresh();
    const un = listen<FfmpegProgress>("ffmpeg-progress", (e) => {
      const p = e.payload;
      if (p.phase === "error") {
        setProgress(null);
        setError(p.message ?? "download failed");
        refresh();
      } else if (p.phase === "done") {
        setProgress(null);
        setError(null);
        refresh();
      } else {
        setProgress(p);
      }
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  /** Starts the download; the "done" or "error" event reports how it went. */
  const install = () => {
    setError(null);
    setProgress({ phase: "downloading", done: 0, total: 0, message: null });
    return invoke("ffmpeg_install").catch((e) => {
      setProgress(null);
      setError(String(e));
    });
  };
  return { status, progress, error, setError, refresh, install };
}

export function ProgressLine({ progress }: { progress: FfmpegProgress }) {
  const label = { downloading: "Downloading", verifying: "Checking the download", extracting: "Unpacking", done: "Done", error: "" }[progress.phase];
  const pct = progress.phase === "downloading" && progress.total > 0 ? (100 * progress.done) / progress.total : undefined;
  return (
    <div className="ff-progress">
      {label}
      {progress.phase === "downloading" && progress.total > 0 ? " " + mb(progress.done) + " / " + mb(progress.total) : "…"}
      <progress max={100} value={pct} />
    </div>
  );
}
