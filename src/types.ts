export interface AudioDevice {
  name: string;
  isDefault: boolean;
  isHdmi: boolean;
}
export interface Settings {
  audioDevice: string | null;
  libraryFolder: string | null;
  libraryFolders?: string[];
  ffmpegSource?: string | null;
  ffmpegCustomPath?: string | null;
  ffmpegDontAsk?: boolean;
  onlineArt: boolean;
  shuffle?: boolean;
  repeat?: string;
  replaygain?: string;
  replaygainPreamp?: number;
  theme?: "system" | "light" | "dark" | string;
  restoreSession?: boolean;
  sunoSyncIntervalMin?: number;
  sunoIncludeLiked?: boolean;
  sunoDownloadFolder?: string | null;
  sunoDownloadFormat?: string;
  autoHideOneStar?: boolean;
  sunoArtistName?: string | null;
  mediaServerEnabled?: boolean;
  mediaServerDlna?: boolean;
  mediaServerSubsonic?: boolean;
  mediaServerName?: string;
  mediaServerPort?: number;
  mediaServerInterface?: string;
  mediaServerIncludeHidden?: boolean;
  mediaServerIncludeSuno?: boolean;
  mediaServerAllowOutside?: boolean;
}
export interface QueueItem {
  position: number;
  path: string;
  title: string | null;
  artist: string | null;
  album: string | null;
  durationMs: number | null;
}
export interface LibraryRoot {
  path: string;
  online: boolean;
}
export interface Track {
  id: number;
  path: string;
  title: string | null;
  artist: string | null;
  albumArtist: string | null;
  album: string | null;
  genre: string | null;
  composer: string | null;
  comment: string | null;
  grouping: string | null;
  year: number | null;
  trackNo: number | null;
  discNo: number | null;
  bpm: number | null;
  durationMs: number | null;
  bitrate: number | null;
  sampleRate: number | null;
  bitDepth: number | null;
  channels: number | null;
  codec: string | null;
  size: number;
  mtime: number;
  hasArt: boolean;
  rating: number | null;
  favorite: boolean;
  playCount: number;
  skipCount: number;
  lastPlayed: number | null;
  custom1: string | null;
  custom2: string | null;
  custom3: string | null;
  custom4: string | null;
  dateAdded: number | null;
  /** Position in the playlist (playlist lists only). */
  position: number | null;
  source?: string;
  hidden?: boolean;
  sunoId?: string | null;
  downloaded?: boolean;
}
export interface PlayerStatus {
  state: "stopped" | "playing" | "paused";
  path: string | null;
  positionSecs: number;
  durationSecs: number | null;
  /** 0 silent, 1 full. */
  volume: number;
  shuffle: boolean;
  repeat: "off" | "all" | "one";
  queueLen?: number;
  index?: number | null;
  replaygain?: "off" | "track" | "album";
  replaygainPreamp?: number;
  /** From the library, when the playing file is in it. */
  title: string | null;
  artist: string | null;
  /** 0–100, or null when unrated. */
  rating: number | null;
  /** Why a queued file was skipped, if one was (FFmpeg is off, or the file is DRM-protected). */
  error?: string | null;
}
export interface ScanProgress {
  phase: string;
  done: number;
  total: number;
}
export interface ScanSummary {
  filesFound: number;
  added: number;
  updated: number;
  removed: number;
  failed: number;
  /** Problem files stored for this library (skipped, partial tags, wrong extension, DRM). */
  problems: number;
  elapsedMs: number;
  skippedOffline?: number;
}
export interface TagSnapshot {
  title: string | null;
  artist: string | null;
  albumArtist: string | null;
  album: string | null;
  year: number | null;
  trackNumber: number | null;
  discNumber: number | null;
  genre: string | null;
  comment: string | null;
}
export interface CoverInfo {
  present: boolean;
  mime: string | null;
  bytes: number;
  hash: string | null;
}
export interface TrackPlan {
  trackId: number;
  path: string;
  action: string;
  skipReason: string | null;
  before: TagSnapshot;
  after: TagSnapshot;
  coverBefore: CoverInfo;
  coverAfter: CoverInfo;
}
export interface TagEditPlan {
  id: string;
  createdAt: number;
  tracks: TrackPlan[];
  writable: number;
  skipped: number;
  warnings: string[];
}
export interface TagApplyResult {
  batchId: string;
  planId: string;
  written: number;
  skipped: number;
  errors: string[];
  summary: string;
}
export interface TagUndoResult {
  batchId: string;
  restored: number;
  errors: string[];
}
export interface TagBatchRow {
  id: string;
  planId: string | null;
  createdAt: number;
  summary: string;
  status: string;
  trackCount: number;
}
export interface ScanProblem {
  path: string;
  reason: string;
  detail: string;
}
export interface SortKey {
  key: string;
  desc: boolean;
}
export interface AlbumRow {
  albumArtist: string;
  album: string;
  tracks: number;
  year: number | null;
  durationMs: number;
  hasArt: boolean;
  dateAdded: number | null;
}
export interface Rule {
  field: string;
  op: string;
  value: unknown;
}
export interface SmartRules {
  matchAny: boolean;
  rules: Rule[];
  sorts: SortKey[];
  limit: number | null;
}
export interface PlaylistInfo {
  id: number;
  name: string;
  smart: boolean;
  tracks: number;
  missing: number;
  rules: SmartRules | null;
  folderId?: number | null;
}
export interface PlaylistFolder {
  id: number;
  name: string;
  parentId: number | null;
  position: number;
}
export interface UiSession {
  view: string;
  albumArtist: string;
  album: string;
  albumYear: number | null;
  playlistId: number | null;
  search: string;
  sorts: SortKey[];
  albumSort: string;
  showBrowser: boolean;
  genres: string[];
  artists: string[];
  albums: string[];
  queueOpen: boolean;
}
export interface SessionState {
  window: { width: number; height: number; x: number; y: number; maximized: boolean };
  ui: UiSession;
  playback: { queue: string[]; index: number; positionSecs: number; volume: number };
}
export interface AppInfo {
  audioNotice: string | null;
  watching: boolean;
  hashing: { done: number; total: number } | null;
  libraryRoots?: LibraryRoot[];
}
/** A release offered as an online cover (MusicBrainz). */
export interface CoverCandidate {
  provider: string;
  id: string;
  groupId: string | null;
  title: string;
  artist: string;
  year: number | null;
  trackCount: number | null;
  country: string | null;
  providerScore: number | null;
  confidence: number;
  titleScore: number;
  artistScore: number | null;
}
export interface ReviewItem {
  albumArtist: string;
  album: string;
  confidence: number;
  candidate: CoverCandidate | null;
}
export interface AlbumCoverInfo {
  hasLocal: boolean;
  status: string | null;
  confidence: number | null;
  releaseId: string | null;
}
export interface CoverJobStatus {
  running: boolean;
  phase: "idle" | "preparing" | "fetching" | "done" | "cancelled" | "error";
  done: number;
  total: number;
  applied: number;
  review: number;
  none: number;
  errors: number;
  current: string | null;
  message: string | null;
  totalApplied: number;
  totalReview: number;
  totalNone: number;
  totalRejected: number;
}
/** Anything shown as a list of tracks; the backend answers count, page and play for each. */
export type Source =
  | { kind: "library"; search: string; sorts: SortKey[]; genres?: string[]; artists?: string[]; albums?: string[]; showHidden?: boolean; hiddenOnly?: boolean; source?: string }
  | { kind: "album"; albumArtist: string; album: string }
  | { kind: "playlist"; id: number };

export interface M3uImport {
  name: string;
  playlistId: number | null;
  matched: number;
  unmatched: number;
  unmatchedEntries: string[];
}
export interface ItunesPreview {
  tracksInFile: number;
  matched: number;
  unmatched: number;
  ratings: number;
  playCounts: number;
  skipCounts: number;
  playlists: { name: string; matched: number; unmatched: number }[];
  skippedPlaylists: string[];
}



/** What the Settings page shows about the optional FFmpeg decoder (see src-tauri/src/ffmpeg). */
export interface FfmpegStatus {
  enabled: boolean;
  source: "managed" | "system" | "custom" | null;
  path: string | null;
  version: string | null;
  managedInstalled: boolean;
  managedVersion: string | null;
  systemPath: string | null;
  customPath: string | null;
  dontAsk: boolean;
  download: { version: string; sizeBytes: number; host: string } | null;
  installing: boolean;
  platform: string;
  problem: string | null;
}
export interface FfmpegProgress {
  phase: "downloading" | "verifying" | "extracting" | "done" | "error";
  done: number;
  total: number;
  message: string | null;
}
/** Playback errors that start with this mean the file needs the FFmpeg fallback decoder. */
export const NEEDS_FFMPEG = "needs-ffmpeg";
/** Playback errors that contain this mean the file is a DRM-protected WMA and cannot be played. */
export const DRM_WMA = "drm-wma";

/** One row of the moved-file log (a rename, move, or copy that kept its history). */
export interface RelinkLogRow {
  id: number;
  at: number;
  kind: string;
  fromPath: string;
  toPath: string;
  hash: string;
}
