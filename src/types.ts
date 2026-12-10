export interface AudioDevice {
  name: string;
  isDefault: boolean;
  isHdmi: boolean;
}
export interface Settings {
  audioDevice: string | null;
  libraryFolder: string | null;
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
}
export interface PlayerStatus {
  state: "stopped" | "playing" | "paused";
  path: string | null;
  positionSecs: number;
  durationSecs: number | null;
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
  elapsedMs: number;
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
}
export interface AppInfo {
  audioNotice: string | null;
  watching: boolean;
  hashing: { done: number; total: number } | null;
}
/** Anything shown as a list of tracks; the backend answers count, page and play for each. */
export type Source =
  | { kind: "library"; search: string; sorts: SortKey[] }
  | { kind: "album"; albumArtist: string; album: string }
  | { kind: "playlist"; id: number };

