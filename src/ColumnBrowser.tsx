import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export interface BrowserSel {
  genres: string[];
  artists: string[];
  albums: string[];
}

const EMPTY: BrowserSel = { genres: [], artists: [], albums: [] };

function label(column: "genre" | "artist" | "album", value: string) {
  if (value !== "") return value;
  return column === "genre" ? "(No genre)" : column === "artist" ? "(No artist)" : "(No album)";
}

function Column({
  title,
  column,
  values,
  selected,
  onPick,
}: {
  title: string;
  column: "genre" | "artist" | "album";
  values: string[];
  selected: string[];
  onPick: (next: string[]) => void;
}) {
  const all = selected.length === 0;
  const toggle = (value: string, multi: boolean) => {
    if (!multi) {
      onPick(selected.length === 1 && selected[0] === value ? [] : [value]);
      return;
    }
    onPick(selected.includes(value) ? selected.filter((v) => v !== value) : [...selected, value]);
  };
  return (
    <div className="browser-col">
      <div className="browser-head">{title}</div>
      <div className="browser-list">
        <button type="button" className={"browser-item" + (all ? " on" : "")} onClick={() => onPick([])}>
          All
        </button>
        {values.map((v) => (
          <button
            type="button"
            key={v || "(empty)"}
            className={"browser-item" + (selected.includes(v) ? " on" : "")}
            onClick={(e) => toggle(v, e.ctrlKey || e.metaKey)}
            title={label(column, v)}
          >
            {label(column, v)}
          </button>
        ))}
      </div>
    </div>
  );
}

/** Genre → Artist → Album browser. Values come from SQLite, not from the songs table pages. */
export function ColumnBrowser({
  search,
  sel,
  reloadTick,
  onChange,
  onError,
}: {
  search: string;
  sel: BrowserSel;
  reloadTick: number;
  onChange: (next: BrowserSel) => void;
  onError: (e: unknown) => void;
}) {
  const [genres, setGenres] = useState<string[]>([]);
  const [artists, setArtists] = useState<string[]>([]);
  const [albums, setAlbums] = useState<string[]>([]);

  useEffect(() => {
    const args = { search, genres: sel.genres, artists: sel.artists, albums: sel.albums };
    invoke<string[]>("browser_values", { column: "genre", ...args }).then(setGenres).catch(onError);
    invoke<string[]>("browser_values", { column: "artist", ...args }).then(setArtists).catch(onError);
    invoke<string[]>("browser_values", { column: "album", ...args }).then(setAlbums).catch(onError);
  }, [search, sel.genres, sel.artists, sel.albums, reloadTick, onError]);

  return (
    <div className="browser">
      <Column
        title="Genre. Filters the songs list. Does not change tags."
        column="genre"
        values={genres}
        selected={sel.genres}
        onPick={(genres) => onChange({ genres, artists: [], albums: [] })}
      />
      <Column
        title="Artist. Filters albums and songs. Does not change tags."
        column="artist"
        values={artists}
        selected={sel.artists}
        onPick={(artists) => onChange({ ...sel, artists, albums: [] })}
      />
      <Column
        title="Album. Filters the songs list. Does not change tags."
        column="album"
        values={albums}
        selected={sel.albums}
        onPick={(albums) => onChange({ ...sel, albums })}
      />
    </div>
  );
}

export { EMPTY as emptyBrowser };
