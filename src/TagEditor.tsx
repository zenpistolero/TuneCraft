import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import type { TagApplyResult, TagBatchRow, TagEditPlan, Track } from "./types";
import { HelpTip, helpTitle } from "./HelpTip";

const FIELDS: { key: string; label: string; kind: "text" | "num" }[] = [
  { key: "title", label: "Title", kind: "text" },
  { key: "artist", label: "Artist", kind: "text" },
  { key: "albumArtist", label: "Album artist", kind: "text" },
  { key: "album", label: "Album", kind: "text" },
  { key: "year", label: "Year", kind: "num" },
  { key: "trackNumber", label: "Track", kind: "num" },
  { key: "discNumber", label: "Disc", kind: "num" },
  { key: "genre", label: "Genre", kind: "text" },
  { key: "comment", label: "Comment", kind: "text" },
];

type FieldState = { change: boolean; clear: boolean; value: string };

function initialFields(tracks: Track[]): Record<string, FieldState> {
  const one = tracks.length === 1 ? tracks[0] : null;
  const pick = (v: string | number | null | undefined) => (v == null ? "" : String(v));
  return {
    title: { change: !!one, clear: false, value: pick(one?.title) },
    artist: { change: !!one, clear: false, value: pick(one?.artist) },
    albumArtist: { change: !!one, clear: false, value: pick(one?.albumArtist) },
    album: { change: !!one, clear: false, value: pick(one?.album) },
    year: { change: !!one, clear: false, value: pick(one?.year) },
    trackNumber: { change: !!one, clear: false, value: pick(one?.trackNo) },
    discNumber: { change: !!one, clear: false, value: pick(one?.discNo) },
    genre: { change: !!one, clear: false, value: pick(one?.genre) },
    comment: { change: !!one, clear: false, value: pick(one?.comment) },
  };
}

function show(v: string | number | null | undefined) {
  return v == null || v === "" ? "—" : String(v);
}

export function TagEditor({
  tracks,
  onClose,
  onApplied,
  onError,
}: {
  tracks: Track[];
  onClose: () => void;
  onApplied: () => void;
  onError: (e: unknown) => void;
}) {
  const [fields, setFields] = useState(() => initialFields(tracks));
  const [coverPath, setCoverPath] = useState<string | null>(null);
  const [removeCover, setRemoveCover] = useState(false);
  const [plan, setPlan] = useState<TagEditPlan | null>(null);
  const [applied, setApplied] = useState<TagApplyResult | null>(null);
  const [history, setHistory] = useState<TagBatchRow[] | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setFields(initialFields(tracks));
    setPlan(null);
    setApplied(null);
  }, [tracks]);

  const setField = (key: string, patch: Partial<FieldState>) =>
    setFields((f) => ({ ...f, [key]: { ...f[key], ...patch } }));

  const buildRequest = () => {
    const changes: Record<string, string | number | null> = {};
    for (const f of FIELDS) {
      const st = fields[f.key];
      if (!st.change) continue;
      if (st.clear || st.value.trim() === "") {
        changes[f.key] = null;
      } else if (f.kind === "num") {
        const n = Number(st.value);
        if (!Number.isFinite(n)) throw new Error(f.label + " must be a number");
        changes[f.key] = n;
      } else {
        changes[f.key] = st.value;
      }
    }
    const cover = removeCover ? { remove: true } : coverPath ? { path: coverPath } : undefined;
    return { ids: tracks.map((t) => t.id), changes, cover };
  };

  const preview = () => {
    setBusy(true);
    try {
      const request = buildRequest();
      invoke<TagEditPlan>("tags_plan", { request })
        .then((p) => {
          setPlan(p);
          setApplied(null);
        })
        .catch(onError)
        .finally(() => setBusy(false));
    } catch (e) {
      setBusy(false);
      onError(e);
    }
  };

  const apply = () => {
    if (!plan) return;
    setBusy(true);
    invoke<TagApplyResult>("tags_apply", { planId: plan.id, confirm: true })
      .then((r) => {
        setApplied(r);
        onApplied();
      })
      .catch(onError)
      .finally(() => setBusy(false));
  };

  const undo = (batchId?: string) => {
    setBusy(true);
    invoke("tags_undo", { batchId: batchId ?? applied?.batchId ?? null })
      .then(() => {
        onApplied();
        return invoke<TagBatchRow[]>("tags_history", { limit: 30 });
      })
      .then(setHistory)
      .catch(onError)
      .finally(() => setBusy(false));
  };

  const loadHistory = () => {
    invoke<TagBatchRow[]>("tags_history", { limit: 30 }).then(setHistory).catch(onError);
  };

  const pickCover = () => {
    open({
      multiple: false,
      filters: [{ name: "Cover image", extensions: ["jpg", "jpeg", "png"] }],
    })
      .then((p) => {
        if (typeof p === "string") {
          setCoverPath(p);
          setRemoveCover(false);
        }
      })
      .catch(onError);
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal tageditor" role="dialog" aria-label="Edit tags" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <h2>Edit tags</h2>
          <HelpTip id="editTags" />
          <button onClick={onClose}>Close</button>
        </div>
        <p className="muted">
          {tracks.length} track{tracks.length === 1 ? "" : "s"}. Nothing is written until you confirm the preview.
        </p>

        {!plan && !history && (
          <>
            <div className="tagfields">
              {FIELDS.map((f) => {
                const st = fields[f.key];
                return (
                  <label key={f.key} className="tagfield">
                    <input
                      type="checkbox"
                      checked={st.change}
                      onChange={(e) => setField(f.key, { change: e.target.checked, clear: false })}
                    />
                    <span>{f.label}</span>
                    <input
                      disabled={!st.change || st.clear}
                      value={st.clear ? "" : st.value}
                      placeholder={tracks.length > 1 && !st.change ? "unchanged" : ""}
                      onChange={(e) => setField(f.key, { value: e.target.value, change: true, clear: false })}
                    />
                    <button
                      type="button"
                      disabled={!st.change}
                      onClick={() => setField(f.key, { clear: !st.clear, change: true })}
                    >
                      {st.clear ? "Keep" : "Clear"}
                    </button>
                  </label>
                );
              })}
            </div>
            <div className="ff-buttons">
              <button type="button" onClick={pickCover}>
                {coverPath ? "Cover: " + coverPath.split(/[/\\]/).pop() : "Choose cover…"}
              </button>
              <label className="check">
                <input
                  type="checkbox"
                  checked={removeCover}
                  onChange={(e) => {
                    setRemoveCover(e.target.checked);
                    if (e.target.checked) setCoverPath(null);
                  }}
                />
                Remove embedded cover
              </label>
            </div>
            <p className="muted">Cover art must be a JPEG or PNG no larger than 8 MB.</p>
            <div className="ff-buttons">
              <button className="primary" disabled={busy} onClick={preview} title={helpTitle("editTags")}>
                Preview
              </button>
              <button type="button" onClick={loadHistory}>
                Edit history
              </button>
            </div>
          </>
        )}

        {plan && !applied && (
          <>
            <p>
              Plan {plan.id}: {plan.writable} writable, {plan.skipped} skipped.
            </p>
            {plan.warnings.length > 0 && (
              <ul className="tagwarn">
                {plan.warnings.map((w) => (
                  <li key={w}>{w}</li>
                ))}
              </ul>
            )}
            <div className="tagdiff">
              {plan.tracks.map((t) => (
                <div key={t.path} className="tagdiffrow">
                  <div className="path">{t.path}</div>
                  {t.action === "skip" ? (
                    <div className="warn">Skipped: {t.skipReason}</div>
                  ) : (
                    <table>
                      <tbody>
                        {FIELDS.map((f) => {
                          const before = t.before[f.key as keyof typeof t.before];
                          const after = t.after[f.key as keyof typeof t.after];
                          if (before === after) return null;
                          return (
                            <tr key={f.key}>
                              <td>{f.label}</td>
                              <td>{show(before)}</td>
                              <td>→</td>
                              <td>{show(after)}</td>
                            </tr>
                          );
                        })}
                        {t.coverBefore.present !== t.coverAfter.present || t.coverBefore.hash !== t.coverAfter.hash ? (
                          <tr>
                            <td>Cover</td>
                            <td>{t.coverBefore.present ? t.coverBefore.bytes + " bytes" : "none"}</td>
                            <td>→</td>
                            <td>{t.coverAfter.present ? t.coverAfter.bytes + " bytes" : "none"}</td>
                          </tr>
                        ) : null}
                      </tbody>
                    </table>
                  )}
                </div>
              ))}
            </div>
            <div className="ff-buttons">
              <button className="primary" disabled={busy || plan.writable === 0} onClick={apply}>
                Confirm & Apply
              </button>
              <button disabled={busy} onClick={() => setPlan(null)}>
                Back
              </button>
            </div>
          </>
        )}

        {applied && (
          <>
            <p>
              {applied.summary}. Batch {applied.batchId || "—"}.
            </p>
            {applied.errors.length > 0 && (
              <ul className="tagwarn">
                {applied.errors.map((e) => (
                  <li key={e}>{e}</li>
                ))}
              </ul>
            )}
            <div className="ff-buttons">
              <button disabled={busy || !applied.batchId} onClick={() => undo(applied.batchId)}>
                Undo
              </button>
              <button onClick={onClose}>Done</button>
            </div>
          </>
        )}

        {history && (
          <>
            <h3>Edit history</h3>
            {history.length === 0 && <p className="muted">No tag edits yet.</p>}
            <ul className="relink">
              {history.map((b) => (
                <li key={b.id}>
                  <div>
                    {b.status} · {b.trackCount} track(s) · {b.summary}
                  </div>
                  <div className="muted">{new Date(b.createdAt).toLocaleString()}</div>
                  {b.status === "applied" && (
                    <button disabled={busy} onClick={() => undo(b.id)}>
                      Undo
                    </button>
                  )}
                </li>
              ))}
            </ul>
            <div className="ff-buttons">
              <button onClick={() => setHistory(null)}>Back</button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
