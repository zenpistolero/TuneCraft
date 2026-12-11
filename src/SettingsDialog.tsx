import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { ProgressLine, mb, useFfmpeg } from "./ffmpeg";

/** The Settings window. It will grow tabs (see ROADMAP.md); for now it has "Extra formats". */
export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const { status, progress, error, setError, refresh, install } = useFfmpeg();
  const act = (cmd: string, args?: Record<string, unknown>) =>
    invoke(cmd, args).then(() => setError(null)).catch((e) => setError(String(e))).finally(refresh);
  const choose = async () => {
    const file = await open({ multiple: false, title: "Choose the ffmpeg program" });
    if (typeof file === "string") act("ffmpeg_use", { source: "custom", customPath: file });
  };
  const busy = progress !== null || status?.installing;

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal settings" role="dialog" aria-label="Settings" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <h2>Settings</h2>
          <button onClick={onClose}>Close</button>
        </div>
        <div className="tabs">
          <button className="tab active">Extra formats</button>
        </div>
        <section>
          <h3>Extra formats (FFmpeg)</h3>
          <p className="muted">
            TuneCraft plays MP3, AAC/M4A, FLAC, Ogg Vorbis, WAV and ALAC itself. Windows Media Audio (WMA, including WMA Lossless)
            and other formats need the free FFmpeg program. FFmpeg is not part of TuneCraft: it is downloaded from its publisher
            on request, checked against a known checksum and kept in TuneCraft's own data folder. It runs as a separate program
            and is only used for files TuneCraft cannot play itself.
          </p>
          {!status ? (
            <p>Loading…</p>
          ) : (
            <>
              <p>
                <strong>{status.enabled ? "On" : "Off"}</strong>
                {status.enabled && status.version && " — FFmpeg " + status.version}
                {status.enabled && status.source && " (" + { managed: "downloaded by TuneCraft", system: "found on the PATH", custom: "chosen file" }[status.source] + ")"}
              </p>
              {status.path && status.enabled && <p className="muted path">{status.path}</p>}
              {status.problem && <p className="error">{status.problem}</p>}
              {progress && <ProgressLine progress={progress} />}
              {error && <p className="error">{error}</p>}
              <div className="ff-buttons">
                {status.download ? (
                  <button disabled={busy || status.source === "managed" && status.managedInstalled} onClick={install}>
                    Enable extra formats (FFmpeg)
                  </button>
                ) : (
                  <span className="muted">No download is listed for this computer ({status.platform}); use your own FFmpeg below.</span>
                )}
                {busy && <button onClick={() => invoke("ffmpeg_cancel")}>Cancel</button>}
                {status.managedInstalled && (
                  <button disabled={busy} onClick={() => act("ffmpeg_remove")}>Remove downloaded FFmpeg</button>
                )}
                {status.enabled && status.source !== "managed" && (
                  <button onClick={() => act("ffmpeg_use", { source: null, customPath: null })}>Turn off</button>
                )}
              </div>
              {status.download && (
                <p className="muted">
                  Download: FFmpeg {status.download.version} from {status.download.host}, about {mb(status.download.sizeBytes)} (about 2x
                  that on disk). Installed: {status.managedInstalled ? "yes (FFmpeg " + status.managedVersion + ")" : "no"}.
                </p>
              )}
              <h4>Or use an FFmpeg you already have</h4>
              <div className="ff-buttons">
                <button
                  disabled={!status.systemPath || (status.enabled && status.source === "system")}
                  onClick={() => act("ffmpeg_use", { source: "system", customPath: null })}
                  title={status.systemPath ?? "No ffmpeg was found on the PATH"}
                >
                  Use FFmpeg from the PATH
                </button>
                <button onClick={choose}>Choose ffmpeg file…</button>
                {status.managedInstalled && status.source !== "managed" && (
                  <button onClick={() => act("ffmpeg_use", { source: "managed", customPath: null })}>Use the downloaded FFmpeg</button>
                )}
              </div>
              <p className="muted">
                {status.systemPath ? "Found on the PATH: " + status.systemPath : "No ffmpeg found on the PATH."}
                {status.customPath && " Chosen file: " + status.customPath}
              </p>
              <label className="check">
                <input
                  type="checkbox"
                  checked={status.dontAsk}
                  onChange={(e) => act("ffmpeg_dont_ask", { value: e.target.checked })}
                />
                Don't offer to enable FFmpeg when I play a file that needs it
              </label>
            </>
          )}
        </section>
      </div>
    </div>
  );
}
