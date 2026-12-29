import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ProgressLine, mb, useFfmpeg } from "./ffmpeg";
import { HelpTip, helpTitle } from "./HelpTip";

/**
 * Shown when the user plays a file that needs FFmpeg while it is off. "Download and enable"
 * downloads it and then plays the file right away (onEnabled runs the original play request).
 */
export function FfmpegPrompt({
  fileName,
  onEnabled,
  onClose,
}: {
  fileName: string | null;
  onEnabled: () => void;
  onClose: () => void;
}) {
  const { status, progress, error, install } = useFfmpeg();
  const started = useRef(false);

  // The download finished: the status now says enabled.
  useEffect(() => {
    if (started.current && status?.enabled && !progress) onEnabled();
  }, [status?.enabled, progress]); // eslint-disable-line react-hooks/exhaustive-deps

  const busy = progress !== null;
  return (
    <div className="modal-backdrop">
      <div className="modal" role="dialog" aria-label="FFmpeg needed">
        <h2>This file needs FFmpeg</h2>
        <HelpTip id="ffmpeg" />
        <p>
          {fileName ? <strong>{fileName}</strong> : "This file"} is in a format TuneCraft cannot play by itself (Windows Media Audio
          and similar). The free FFmpeg program can play it.
        </p>
        <p className="muted">
          {status?.download
            ? "TuneCraft will download FFmpeg " + status.download.version + " from " + status.download.host + " (about " + mb(status.download.sizeBytes) + "), check its checksum and keep it in its own data folder. You can remove it any time in Settings."
            : "No download is listed for this computer. Open Settings to choose an FFmpeg you installed yourself."}
        </p>
        {progress && <ProgressLine progress={progress} />}
        {error && <p className="error">{error}</p>}
        <div className="ff-buttons">
          <button
            className="primary"
            disabled={busy || !status?.download}
            title={helpTitle("ffmpeg")}
            onClick={() => {
              started.current = true;
              install();
            }}
          >
            Download and enable FFmpeg
          </button>
          <button disabled={busy} onClick={onClose}>Not now</button>
          <button
            disabled={busy}
            onClick={() => invoke("ffmpeg_dont_ask", { value: true }).finally(onClose)}
          >
            Don't ask again
          </button>
        </div>
      </div>
    </div>
  );
}
