import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { HelpTip } from "./HelpTip";
import type { PlayerStatus, Track } from "./types";

interface SunoStatus {
  connected: boolean;
  kind?: string;
  handle?: string | null;
  clipCount: number;
  libraryNeedsSignIn?: boolean;
  sync?: { running: boolean; phase: string; done: number; imported: number; error?: string | null };
}

interface Clip {
  id: string;
  title?: string | null;
  style?: string | null;
  negativeStyle?: string | null;
  model?: string | null;
  controlsJson?: string | null;
  vocalGender?: string | null;
  createdAt?: string | null;
  playCount?: number | null;
  likeCount?: number | null;
  commentCount?: number | null;
  songUrl?: string | null;
  coverImageLargeUrl?: string | null;
  lyrics?: string | null;
  workspaceName?: string | null;
  coverAudioId?: string | null;
  extendAudioId?: string | null;
  handle?: string | null;
  owned?: boolean;
  localPath?: string | null;
}

/** Details, lyrics and download for the selected or playing Suno track. */
export function SunoPanel({
  track,
  status,
  onClose,
  onError,
  onChanged,
}: {
  track: Track | null;
  status: PlayerStatus | null;
  onClose: () => void;
  onError: (e: unknown) => void;
  onChanged: () => void;
}) {
  const id = track?.sunoId ?? (track?.path?.startsWith("suno://") ? track.path.slice(7) : null);
  const [clip, setClip] = useState<Clip | null>(null);
  const [lyrics, setLyrics] = useState<{ lyrics?: string | null; alignment?: { words?: { word: string; start_s: number; end_s: number }[] } } | null>(null);
  const [plan, setPlan] = useState<{ id: string; items: { dest: string; skip?: string | null }[] } | null>(null);

  useEffect(() => {
    if (!id) return;
    invoke<{ clip: Clip }>("suno_clip", { id }).then((v) => setClip(v.clip)).catch(onError);
    invoke<typeof lyrics>("suno_lyrics", { id }).then(setLyrics).catch(() => setLyrics(null));
  }, [id, onError]);

  if (!id) return null;
  const pos = status?.positionSecs ?? 0;
  const words = lyrics?.alignment?.words ?? [];
  const copy = (text: string) => navigator.clipboard.writeText(text).catch(onError);

  const download = async () => {
    try {
      const settings = await invoke<{ sunoDownloadFolder?: string | null; sunoDownloadFormat?: string }>("get_settings");
      const folder = settings.sunoDownloadFolder;
      if (!folder) {
        onError("Choose a Suno download folder in Settings → Suno first.");
        return;
      }
      const p = await invoke<typeof plan>("suno_download_plan", {
        request: { ids: [id], format: settings.sunoDownloadFormat || "mp3", folder, confirmCredit: false },
      });
      setPlan(p);
    } catch (e) {
      onError(e);
    }
  };

  return (
    <aside className="suno-panel" aria-label="Suno details">
      <div className="modal-head">
        <h2>Suno</h2>
        <button onClick={onClose}>Close</button>
      </div>
      {clip?.coverImageLargeUrl && <img className="suno-art" src={clip.coverImageLargeUrl} alt="" />}
      <h3>{clip?.title ?? track?.title}</h3>
      <p className="muted">{clip?.handle}{clip?.owned === false ? " · liked, not owned" : ""}</p>
      <dl className="suno-meta">
        <dt>Style</dt><dd>{clip?.style ?? "—"} <button type="button" onClick={() => clip?.style && copy(clip.style)}>Copy</button></dd>
        <dt>Negative style</dt><dd>{clip?.negativeStyle ?? "—"}</dd>
        <dt>Model</dt><dd>{clip?.model ?? "—"}</dd>
        <dt>Controls</dt><dd>{clip?.controlsJson ?? "—"}</dd>
        <dt>Vocal gender</dt><dd>{clip?.vocalGender ?? "—"}</dd>
        <dt>Created</dt><dd>{clip?.createdAt ?? "—"}</dd>
        <dt>Plays / likes / comments</dt><dd>{clip?.playCount ?? 0} / {clip?.likeCount ?? 0} / {clip?.commentCount ?? 0}</dd>
        <dt>Workspace</dt><dd>{clip?.workspaceName ?? "Suno"}</dd>
        <dt>Lineage</dt>
        <dd>
          {clip?.coverAudioId && <span>Cover of {clip.coverAudioId} </span>}
          {clip?.extendAudioId && <span>Extended from {clip.extendAudioId}</span>}
          {!clip?.coverAudioId && !clip?.extendAudioId && "—"}
        </dd>
      </dl>
      {clip?.songUrl && (
        <p>
          <a href={clip.songUrl} target="_blank" rel="noreferrer">Open on suno.com</a>
        </p>
      )}
      <p>
        <button type="button" onClick={() => clip?.lyrics && copy(clip.lyrics)} title="Copy lyrics to the clipboard. Does not change suno.com.">Copy lyrics</button>
        <button type="button" onClick={download} title="Preview a download into the folder chosen in Settings. Needs confirm. Does not change suno.com.">Download…</button>
        <HelpTip
          label="Download"
          does="Saves an MP3 or WAV into the folder chosen in Settings, after a preview."
          doesNot="Never deletes or changes anything on suno.com. A download credit is spent only if you confirm it."
          touchesDisk={true}
          usesNetwork={true}
        />
      </p>
      {plan && (
        <div className="preview">
          <p>Will write {plan.items[0]?.dest}</p>
          {plan.items[0]?.skip && <p className="warn">{plan.items[0].skip}</p>}
          <button
            type="button"
            onClick={() =>
              invoke("suno_download_apply", { planId: plan.id, confirm: true, confirmCredit: false })
                .then(() => {
                  setPlan(null);
                  onChanged();
                })
                .catch(onError)
            }
          >
            Confirm download
          </button>
          <button type="button" onClick={() => invoke("suno_download_undo", { planId: plan.id }).catch(onError)}>
            Undo
          </button>
        </div>
      )}
      <div className="lyrics">
        <h3>Lyrics</h3>
        {words.length > 0 ? (
          <p>
            {words.map((w, i) => (
              <span key={i} className={pos >= w.start_s && pos < w.end_s ? "lyric-now" : undefined}>
                {w.word}
              </span>
            ))}
          </p>
        ) : (
          <pre>{lyrics?.lyrics ?? clip?.lyrics ?? "No lyrics"}</pre>
        )}
      </div>
    </aside>
  );
}

export function useSunoStatus() {
  const [st, setSt] = useState<SunoStatus | null>(null);
  const refresh = () => invoke<SunoStatus>("suno_status").then(setSt).catch(() => setSt(null));
  useEffect(() => {
    refresh();
  }, []);
  return { st, refresh };
}
