import { useMemo, useState, type DragEvent } from "react";
import type { PlaylistFolder, PlaylistInfo } from "./types";

interface Props {
  playlists: PlaylistInfo[];
  folders: PlaylistFolder[];
  activeId: number | null;
  onOpen: (id: number) => void;
  onMovePlaylist: (playlistId: number, folderId: number | null) => void;
  onRenameFolder: (id: number, name: string) => void;
  onDeleteFolder: (id: number) => void;
  onMoveFolder: (id: number, parentId: number | null) => void;
}

function childrenOf(folders: PlaylistFolder[], parentId: number | null) {
  return folders
    .filter((f) => (f.parentId ?? null) === parentId)
    .sort((a, b) => a.position - b.position || a.id - b.id);
}

function playlistsIn(playlists: PlaylistInfo[], folderId: number | null) {
  return playlists.filter((p) => (p.folderId ?? null) === folderId);
}

/** Collapsible playlist folders in the sidebar. Playlists can be dragged into a folder. */
export function PlaylistTree({
  playlists,
  folders,
  activeId,
  onOpen,
  onMovePlaylist,
  onRenameFolder,
  onDeleteFolder,
  onMoveFolder,
}: Props) {
  const [collapsed, setCollapsed] = useState<Record<number, boolean>>(() => {
    try {
      return JSON.parse(localStorage.getItem("tc.folderCollapsed") ?? "{}") as Record<number, boolean>;
    } catch {
      return {};
    }
  });
  const [dropId, setDropId] = useState<number | "root" | null>(null);
  const [renaming, setRenaming] = useState<number | null>(null);
  const [menu, setMenu] = useState<{ kind: "folder" | "playlist"; id: number } | null>(null);

  const toggle = (id: number) => {
    setCollapsed((prev) => {
      const next = { ...prev, [id]: !prev[id] };
      localStorage.setItem("tc.folderCollapsed", JSON.stringify(next));
      return next;
    });
  };

  const folderOptions = useMemo(
    () => folders.map((f) => ({ id: f.id, name: f.name })),
    [folders],
  );

  const dropPlaylist = (folderId: number | null, e: DragEvent) => {
    e.preventDefault();
    setDropId(null);
    const raw = e.dataTransfer.getData("text/tunecraft-playlist");
    const id = Number(raw);
    if (id) onMovePlaylist(id, folderId);
    const folder = Number(e.dataTransfer.getData("text/tunecraft-folder"));
    if (folder && folder !== folderId) onMoveFolder(folder, folderId);
  };

  const renderPlaylists = (folderId: number | null) =>
    playlistsIn(playlists, folderId).map((p) => (
      <button
        key={p.id}
        className={"nav" + (activeId === p.id ? " active" : "")}
        draggable
        onDragStart={(e) => {
          e.dataTransfer.setData("text/tunecraft-playlist", String(p.id));
          e.dataTransfer.effectAllowed = "move";
        }}
        onClick={() => onOpen(p.id)}
        onContextMenu={(e) => {
          e.preventDefault();
          setMenu({ kind: "playlist", id: p.id });
        }}
      >
        <span className="pname">{(p.smart ? "✦ " : "♫ ") + p.name}</span>
        <span className="n">{p.tracks}</span>
      </button>
    ));

  const renderFolder = (folder: PlaylistFolder) => {
    const closed = !!collapsed[folder.id];
    return (
      <div key={folder.id}>
        <div
          className={"folder-row" + (dropId === folder.id ? " drop-target" : "")}
          onDragOver={(e) => {
            e.preventDefault();
            setDropId(folder.id);
          }}
          onDragLeave={() => setDropId((cur) => (cur === folder.id ? null : cur))}
          onDrop={(e) => dropPlaylist(folder.id, e)}
        >
          <button type="button" className="folder-twist" onClick={() => toggle(folder.id)} aria-label={closed ? "Expand folder" : "Collapse folder"}>
            {closed ? "▸" : "▾"}
          </button>
          {renaming === folder.id ? (
            <input
              className="rename"
              autoFocus
              defaultValue={folder.name}
              onBlur={(e) => {
                setRenaming(null);
                if (e.target.value.trim() && e.target.value !== folder.name) onRenameFolder(folder.id, e.target.value);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                if (e.key === "Escape") setRenaming(null);
              }}
            />
          ) : (
            <button
              type="button"
              className="nav"
              draggable
              onDragStart={(e) => {
                e.dataTransfer.setData("text/tunecraft-folder", String(folder.id));
                e.dataTransfer.effectAllowed = "move";
              }}
              onDoubleClick={() => setRenaming(folder.id)}
              onContextMenu={(e) => {
                e.preventDefault();
                setMenu({ kind: "folder", id: folder.id });
              }}
            >
              <span className="pname">📁 {folder.name}</span>
            </button>
          )}
        </div>
        {!closed && (
          <div className="folder-children">
            {childrenOf(folders, folder.id).map(renderFolder)}
            {renderPlaylists(folder.id)}
          </div>
        )}
      </div>
    );
  };

  return (
    <div
      className={dropId === "root" ? "drop-target" : ""}
      onDragOver={(e) => {
        e.preventDefault();
        setDropId("root");
      }}
      onDragLeave={() => setDropId((cur) => (cur === "root" ? null : cur))}
      onDrop={(e) => dropPlaylist(null, e)}
    >
      {childrenOf(folders, null).map(renderFolder)}
      {renderPlaylists(null)}
      {menu && (
        <div className="modal-backdrop" onClick={() => setMenu(null)}>
          <div className="modal" role="dialog" aria-label="Playlist menu" onClick={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <h2>{menu.kind === "folder" ? "Folder" : "Playlist"}</h2>
              <button onClick={() => setMenu(null)}>Close</button>
            </div>
            {menu.kind === "folder" ? (
              <div className="ff-buttons">
                <button
                  onClick={() => {
                    setRenaming(menu.id);
                    setMenu(null);
                  }}
                >
                  Rename
                </button>
                <button
                  className="danger"
                  onClick={() => {
                    onDeleteFolder(menu.id);
                    setMenu(null);
                  }}
                >
                  Delete folder
                </button>
                <label>
                  Move to{" "}
                  <select
                    defaultValue=""
                    onChange={(e) => {
                      const v = e.target.value;
                      onMoveFolder(menu.id, v === "root" ? null : Number(v));
                      setMenu(null);
                    }}
                  >
                    <option value="" disabled>
                      Choose…
                    </option>
                    <option value="root">Root</option>
                    {folderOptions
                      .filter((f) => f.id !== menu.id)
                      .map((f) => (
                        <option key={f.id} value={f.id}>
                          {f.name}
                        </option>
                      ))}
                  </select>
                </label>
              </div>
            ) : (
              <label>
                Move to{" "}
                <select
                  defaultValue=""
                  onChange={(e) => {
                    const v = e.target.value;
                    onMovePlaylist(menu.id, v === "root" ? null : Number(v));
                    setMenu(null);
                  }}
                >
                  <option value="" disabled>
                    Choose…
                  </option>
                  <option value="root">Root</option>
                  {folderOptions.map((f) => (
                    <option key={f.id} value={f.id}>
                      {f.name}
                    </option>
                  ))}
                </select>
              </label>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
