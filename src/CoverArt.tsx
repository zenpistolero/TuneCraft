import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { CoverCandidate, CoverJobStatus, ReviewItem, AlbumCoverInfo } from "./types";
import { HelpTip, helpTitle } from "./HelpTip";

// Online album covers (MusicBrainz and the Cover Art Archive). All the work happens in the backend;
// this file only shows the choices. Local art always wins, and nothing is written to the music folder.

function pct(c: number | null | undefined) {
  return c === null || c === undefined ? "" : Math.round(c * 100) + "%";
}

function detail(c: CoverCandidate) {
  return [c.artist, c.year, c.trackCount ? c.trackCount + " tracks" : null, c.country].filter(Boolean).join(" · ");
}

/** An image from a backend command that returns JPEG bytes (empty = no image). */
function useBlob(load: () => Promise<ArrayBuffer>, deps: unknown[], enabled = true) {
  const [state, setState] = useState<{ url: string | null; done: boolean }>({ url: null, done: false });
  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    let url: string | null = null;
    setState({ url: null, done: false });
    load()
      .then((buf) => {
        if (!alive) return;
        url = buf.byteLength > 0 ? URL.createObjectURL(new Blob([buf], { type: "image/jpeg" })) : null;
        setState({ url, done: true });
      })
      .catch(() => alive && setState({ url: null, done: true }));
    return () => {
      alive = false;
      if (url) URL.revokeObjectURL(url);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, enabled]);
  return state;
}

function Pic({ state, size = 96 }: { state: { url: string | null; done: boolean }; size?: number }) {
  const style = { width: size, height: size };
  return state.url ? (
    <img className="coverpic" style={style} src={state.url} alt="" draggable={false} />
  ) : (
    <div className="coverpic nopic" style={style}>
      {state.done ? "no cover" : "…"}
    </div>
  );
}

function ReviewRow({ item, onDone, onError }: { item: ReviewItem; onDone: () => void; onError: (e: unknown) => void }) {
  const img = useBlob(() => invoke<ArrayBuffer>("cover_review_image", { albumArtist: item.albumArtist, album: item.album }), [
    item.albumArtist,
    item.album,
  ]);
  const act = (cmd: string) =>
    invoke(cmd, { albumArtist: item.albumArtist, album: item.album }).then(onDone).catch(onError);
  return (
    <div className="coverrow">
      <Pic state={img} />
      <div className="covertext">
        <b>{item.album}</b>
        <div>{item.albumArtist || "Unknown Artist"}</div>
        {item.candidate && (
          <div className="dim">
            Found: {item.candidate.title} — {detail(item.candidate)} ({pct(item.confidence)} match)
          </div>
        )}
      </div>
      <button onClick={() => act("cover_accept")}>Use</button>
      <button onClick={() => act("cover_reject")}>Skip</button>
    </div>
  );
}

/** Covers the background job was not sure about, to accept or skip one by one. */
export function ReviewDialog({ onClose, onChanged, onError }: { onClose: () => void; onChanged: () => void; onError: (e: unknown) => void }) {
  const [items, setItems] = useState<ReviewItem[] | null>(null);
  const load = () => invoke<ReviewItem[]>("cover_review_list").then(setItems).catch(onError);
  useEffect(() => {
    load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return (
    <div className="covermodal">
      <div className="coverdialog">
        <div className="coverdialoghead">
          <h3>Covers to review</h3>
          <button onClick={onClose}>Close</button>
        </div>
        {items === null && <p>Loading…</p>}
        {items?.length === 0 && <p className="dim">Nothing to review.</p>}
        <div className="coverlist">
          {items?.slice(0, 100).map((it) => (
            <ReviewRow
              key={it.albumArtist + "\u0001" + it.album}
              item={it}
              onError={onError}
              onDone={() => {
                setItems((cur) => cur && cur.filter((x) => x !== it));
                onChanged();
              }}
            />
          ))}
          {items && items.length > 100 && <p className="dim">{items.length - 100} more after these.</p>}
        </div>
      </div>
    </div>
  );
}

function CandidateRow({ c, onUse }: { c: CoverCandidate; onUse: () => void }) {
  const img = useBlob(() => invoke<ArrayBuffer>("cover_preview", { candidate: c }), [c.id]);
  return (
    <div className="coverrow">
      <Pic state={img} />
      <div className="covertext">
        <b>{c.title}</b>
        <div className="dim">{detail(c)}</div>
        <div className="dim">{pct(c.confidence)} match</div>
      </div>
      <button onClick={onUse} disabled={img.done && !img.url} title={img.done && !img.url ? "This release has no cover" : ""}>
        Use this cover
      </button>
    </div>
  );
}

/** Per-album "Find cover online": candidates with previews, and a choice that is saved for the album. */
export function CoverFinder({
  albumArtist,
  album,
  enabled,
  onClose,
  onChanged,
  onError,
}: {
  albumArtist: string;
  album: string;
  enabled: boolean;
  onClose: () => void;
  onChanged: () => void;
  onError: (e: unknown) => void;
}) {
  const [info, setInfo] = useState<AlbumCoverInfo | null>(null);
  const [found, setFound] = useState<CoverCandidate[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const loadInfo = () => invoke<AlbumCoverInfo>("cover_album_info", { albumArtist, album }).then(setInfo).catch(onError);
  useEffect(() => {
    loadInfo();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [albumArtist, album]);
  const search = () => {
    setBusy(true);
    setNote(null);
    invoke<CoverCandidate[]>("cover_search", { albumArtist, album })
      .then((r) => {
        setFound(r);
        if (r.length === 0) setNote("No matching releases found.");
      })
      .catch((e) => setNote(String(e)))
      .finally(() => setBusy(false));
  };
  useEffect(() => {
    if (enabled) search();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [albumArtist, album, enabled]);
  const use = (c: CoverCandidate) =>
    invoke("cover_apply", { albumArtist, album, candidate: c })
      .then(() => {
        setNote("Saved. " + (info?.hasLocal ? "This album already has local art, which still takes priority." : "The album now shows this cover."));
        loadInfo();
        onChanged();
      })
      .catch((e) => setNote(String(e)));
  const remove = () =>
    invoke("cover_reject", { albumArtist, album })
      .then(() => {
        setNote("Online cover removed.");
        loadInfo();
        onChanged();
      })
      .catch(onError);
  return (
    <div className="covermodal">
      <div className="coverdialog">
        <div className="coverdialoghead">
          <h3>Find cover online</h3>
          <HelpTip id="findCover" />
          <button onClick={onClose}>Close</button>
        </div>
        <p>
          <b>{album}</b> — {albumArtist || "Unknown Artist"}
        </p>
        {!enabled && <p className="warn">Online lookups are off. Turn them on under “Online covers” in the Albums view.</p>}
        {info?.hasLocal && <p className="dim">This album already has art in its files or folder. Local art always wins; an online cover is only a spare.</p>}
        {info?.status === "applied" && (
          <p>
            An online cover is saved ({pct(info.confidence)} match). <button onClick={remove}>Remove it</button>
          </p>
        )}
        {busy && <p>Searching MusicBrainz…</p>}
        {note && <p>{note}</p>}
        <div className="coverlist">
          {found?.map((c) => (
            <CandidateRow key={c.id} c={c} onUse={() => use(c)} />
          ))}
        </div>
        <p className="dim">Covers come from the Cover Art Archive and belong to their owners; TuneCraft only shows them here.</p>
      </div>
    </div>
  );
}

/** The "Online covers" control in the Albums bar: on/off, fetch missing covers, progress, review. */
export function CoverBar({
  enabled,
  onEnabled,
  onChanged,
  onError,
}: {
  enabled: boolean;
  onEnabled: (on: boolean) => void;
  onChanged: () => void;
  onError: (e: unknown) => void;
}) {
  const [open, setOpen] = useState(false);
  const [reviewing, setReviewing] = useState(false);
  const [st, setSt] = useState<CoverJobStatus | null>(null);
  const wasRunning = useRef(false);
  useEffect(() => {
    const poll = () =>
      invoke<CoverJobStatus>("cover_job_status")
        .then((s) => {
          setSt(s);
          if (wasRunning.current && !s.running) onChanged();
          wasRunning.current = s.running;
        })
        .catch(() => {});
    poll();
    const t = setInterval(poll, st?.running || open ? 1500 : 5000);
    return () => clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, st?.running]);

  const toggle = (on: boolean) =>
    invoke("set_online_art", { enabled: on })
      .then(() => onEnabled(on))
      .catch(onError);
  const start = (retry: boolean) => invoke("cover_job_start", { retryNone: retry }).catch(onError);
  const running = st?.running ?? false;
  const done = st ? st.done : 0;
  return (
    <span className="coverbar">
      <button onClick={() => setOpen(!open)} title={helpTitle("onlineCovers")}>
        {running ? "Covers " + done + " / " + (st?.total ?? 0) : "Online covers…"}
      </button>
      <HelpTip id="onlineCovers" />
      {open && (
        <div className="coverpanel">
          <label>
            <input type="checkbox" checked={enabled} onChange={(e) => toggle(e.target.checked)} /> Look up missing covers online
          </label>
          <div className="dim">
            Uses MusicBrainz and the Cover Art Archive. Only album and artist names are sent, about one request per second. Off by default.
            Covers are cached in the app data folder; your music folder is never written to, and local art always wins.
          </div>
          {enabled && (
            <>
              <div className="coverbuttons">
                <button onClick={() => start(false)} disabled={running}>
                  Fetch missing covers
                </button>
                <button onClick={() => start(true)} disabled={running} title="Search again for albums where nothing was found before">
                  Retry unmatched
                </button>
                <button onClick={() => invoke("cover_job_cancel").catch(onError)} disabled={!running}>
                  Cancel
                </button>
              </div>
              {st && (running || st.phase !== "idle") && (
                <div>
                  {st.phase === "preparing" && "Finding albums without art…"}
                  {st.phase !== "preparing" && st.total > 0 && (
                    <>
                      <progress max={st.total} value={st.done} /> {st.done} / {st.total}
                      {" — "}
                      {st.applied} added, {st.review} to review, {st.none} not found{st.errors > 0 ? ", " + st.errors + " errors" : ""}
                    </>
                  )}
                  {st.phase === "cancelled" && " Cancelled; press Fetch again to resume."}
                  {st.phase === "done" && " Finished."}
                  {st.phase === "error" && <span className="error"> Stopped: {st.message}</span>}
                  {st.current && running && <div className="dim">{st.current}</div>}
                </div>
              )}
              {st && (
                <div className="dim">
                  Saved so far: {st.totalApplied} covers, {st.totalReview} waiting for review, {st.totalNone} not found.
                </div>
              )}
              <button onClick={() => setReviewing(true)} disabled={!st || st.totalReview === 0}>
                Review {st ? st.totalReview : 0} cover{st?.totalReview === 1 ? "" : "s"}…
              </button>
            </>
          )}
        </div>
      )}
      {reviewing && <ReviewDialog onClose={() => setReviewing(false)} onChanged={onChanged} onError={onError} />}
    </span>
  );
}
