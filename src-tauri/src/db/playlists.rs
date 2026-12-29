//! Playlists: manual (an ordered list of paths) and smart (saved rules). Both live in the
//! database next to user data and are keyed by file path, never by track id, so they survive
//! rescans and index rebuilds. A manual playlist entry whose file is missing is kept, hidden
//! from the list and counted as "missing", and comes back when the file does.

use std::path::{Path, PathBuf};

use rusqlite::types::Value as Sql;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use super::source::SourceSql;
use super::{Db, SortKey, Source, TrackRow, now_ms, order_by};

/// How a rule compares a field with its value.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    /// Text: equals (ignoring case). Yes/no fields: is the given value.
    Is,
    IsNot,
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    /// Text: empty. Numbers and dates: not set.
    IsEmpty,
    NotEmpty,
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    /// Dates: within the last N days.
    InLastDays,
    /// Dates: not within the last N days (including never).
    NotInLastDays,
    /// Dates: before / after a time in milliseconds since the epoch.
    Before,
    After,
}

/// One condition: field, operator and value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    pub field: String,
    pub op: Op,
    #[serde(default)]
    pub value: Json,
}

/// The saved definition of a smart playlist.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SmartRules {
    /// False (the default): every rule must match (AND). True: any rule may match (OR).
    pub match_any: bool,
    pub rules: Vec<Rule>,
    pub sorts: Vec<SortKey>,
    /// Keep at most this many tracks.
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistInfo {
    pub id: i64,
    pub name: String,
    pub smart: bool,
    /// Tracks currently in the list (for a manual playlist, only those whose file is known).
    pub tracks: i64,
    /// Manual playlist entries whose file is not in the library right now.
    pub missing: i64,
    pub rules: Option<SmartRules>,
    /// Folder this playlist sits in; `None` is the root of the sidebar.
    pub folder_id: Option<i64>,
}

/// A folder that groups playlists (and other folders) in the sidebar.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistFolder {
    pub id: i64,
    pub name: String,
    pub parent_id: Option<i64>,
    pub position: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Num,
    Bool,
    Date,
}

/// SQL expression and type for a field a rule may use (the field name comes from the UI).
fn field_info(name: &str) -> Option<(&'static str, Kind)> {
    use Kind::*;
    Some(match name {
        "title" => ("COALESCE(t.title, '')", Text),
        "artist" => ("COALESCE(t.artist, '')", Text),
        "album_artist" => ("COALESCE(t.album_artist, '')", Text),
        "album" => ("COALESCE(t.album, '')", Text),
        "genre" => ("COALESCE(t.genre, '')", Text),
        "composer" => ("COALESCE(t.composer, '')", Text),
        "comment" => ("COALESCE(t.comment, '')", Text),
        "grouping" => ("COALESCE(t.grouping, '')", Text),
        "codec" => ("COALESCE(t.codec, '')", Text),
        "path" => ("t.path", Text),
        "custom1" => ("COALESCE(u.custom1, '')", Text),
        "custom2" => ("COALESCE(u.custom2, '')", Text),
        "custom3" => ("COALESCE(u.custom3, '')", Text),
        "custom4" => ("COALESCE(u.custom4, '')", Text),
        "year" => ("t.year", Num),
        "track_no" => ("t.track_no", Num),
        "disc_no" => ("t.disc_no", Num),
        "bpm" => ("t.bpm", Num),
        "bitrate" => ("t.bitrate", Num),
        "sample_rate" => ("t.sample_rate", Num),
        "bit_depth" => ("t.bit_depth", Num),
        "channels" => ("t.channels", Num),
        "size" => ("t.size", Num),
        "duration" => ("(t.duration_ms / 1000.0)", Num),
        "rating" => ("u.rating", Num),
        "play_count" => ("COALESCE(u.play_count, 0)", Num),
        "skip_count" => ("COALESCE(u.skip_count, 0)", Num),
        "favorite" => ("COALESCE(u.favorite, 0)", Bool),
        "hidden" => ("COALESCE(u.hidden, 0)", Bool),
        "source" => ("COALESCE(t.source, 'local')", Text),
        "last_played" => ("u.last_played", Date),
        "date_added" => ("u.date_added", Date),
        "mtime" => ("t.mtime", Date),
        _ => return None,
    })
}

fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn text_of(rule: &Rule) -> Result<String, String> {
    match &rule.value {
        Json::String(s) => Ok(s.clone()),
        Json::Number(n) => Ok(n.to_string()),
        _ => Err(format!("{} needs a text value", rule.field)),
    }
}

fn number_of(rule: &Rule) -> Result<f64, String> {
    let parsed: Option<f64> = match &rule.value {
        Json::Number(n) => n.as_f64(),
        Json::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    parsed.ok_or_else(|| format!("{} needs a number", rule.field))
}

fn flag_of(rule: &Rule) -> Result<bool, String> {
    match &rule.value {
        Json::Bool(b) => Ok(*b),
        Json::Number(n) => Ok(n.as_f64().is_some_and(|v| v != 0.0)),
        Json::String(s) if s == "true" => Ok(true),
        Json::String(s) if s == "false" => Ok(false),
        _ => Err(format!("{} needs yes or no", rule.field)),
    }
}

/// SQL for one rule; values go into "args" as bound parameters.
fn rule_sql(rule: &Rule, now: i64, args: &mut Vec<Sql>) -> Result<String, String> {
    let (e, kind) =
        field_info(&rule.field).ok_or_else(|| format!("unknown field: {}", rule.field))?;
    let bad = || format!("operator {:?} does not apply to {}", rule.op, rule.field);
    use Op::*;
    Ok(match kind {
        Kind::Text => match rule.op {
            Is | IsNot => {
                args.push(Sql::Text(text_of(rule)?));
                format!(
                    "{e} {} ? COLLATE NOCASE",
                    if rule.op == Is { "=" } else { "<>" }
                )
            }
            Contains | NotContains | StartsWith | EndsWith => {
                let v = like_escape(&text_of(rule)?);
                args.push(Sql::Text(match rule.op {
                    StartsWith => format!("{v}%"),
                    EndsWith => format!("%{v}"),
                    _ => format!("%{v}%"),
                }));
                let not = if rule.op == NotContains { "NOT " } else { "" };
                format!("{e} {not}LIKE ? ESCAPE '\\'")
            }
            IsEmpty => format!("{e} = ''"),
            NotEmpty => format!("{e} <> ''"),
            _ => return Err(bad()),
        },
        Kind::Num => match rule.op {
            Eq | Ne | Gt | Ge | Lt | Le => {
                args.push(Sql::Real(number_of(rule)?));
                let sym = match rule.op {
                    Eq => "=",
                    Ne => "<>",
                    Gt => ">",
                    Ge => ">=",
                    Lt => "<",
                    _ => "<=",
                };
                format!("{e} {sym} ?")
            }
            IsEmpty => format!("{e} IS NULL"),
            NotEmpty => format!("{e} IS NOT NULL"),
            _ => return Err(bad()),
        },
        Kind::Bool => match rule.op {
            Is | IsNot => {
                args.push(Sql::Integer(i64::from(flag_of(rule)?)));
                format!("{e} {} ?", if rule.op == Is { "=" } else { "<>" })
            }
            _ => return Err(bad()),
        },
        Kind::Date => match rule.op {
            InLastDays | NotInLastDays => {
                let since = now - (number_of(rule)? * 86_400_000.0) as i64;
                args.push(Sql::Integer(since));
                if rule.op == InLastDays {
                    format!("{e} >= ?")
                } else {
                    format!("({e} IS NULL OR {e} < ?)")
                }
            }
            Before | After => {
                args.push(Sql::Integer(number_of(rule)? as i64));
                format!("{e} {} ?", if rule.op == Before { "<" } else { ">" })
            }
            IsEmpty => format!("{e} IS NULL"),
            NotEmpty => format!("{e} IS NOT NULL"),
            _ => return Err(bad()),
        },
    })
}

/// The WHERE condition (without the word WHERE) and its parameters for a set of rules.
pub fn rules_sql(rules: &SmartRules, now: i64) -> Result<(String, Vec<Sql>), String> {
    if rules.limit.is_some_and(|l| l < 0) {
        return Err("limit cannot be negative".into());
    }
    let mut args = Vec::new();
    let parts = rules
        .rules
        .iter()
        .map(|r| rule_sql(r, now, &mut args).map(|s| format!("({s})")))
        .collect::<Result<Vec<_>, _>>()?;
    let joiner = if rules.match_any { " OR " } else { " AND " };
    let sql = if parts.is_empty() {
        "1 = 1".to_string()
    } else {
        parts.join(joiner)
    };
    Ok((sql, args))
}

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

fn clean_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        Err("a playlist needs a name".into())
    } else {
        Ok(name.to_string())
    }
}

impl Db {
    /// Creates a manual playlist (no rules) or a smart one. Returns its id.
    pub fn create_playlist(&self, name: &str, rules: Option<&SmartRules>) -> Result<i64, String> {
        let name = clean_name(name)?;
        let json = match rules {
            Some(r) => {
                rules_sql(r, 0)?; // checks fields and operators
                Some(serde_json::to_string(r).map_err(|e| e.to_string())?)
            }
            None => None,
        };
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO playlists (name, rules, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                params![name, json, now],
            )
            .map_err(es)?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn rename_playlist(&self, id: i64, name: &str) -> Result<(), String> {
        let name = clean_name(name)?;
        let n = self
            .conn
            .execute(
                "UPDATE playlists SET name = ?1, updated_at = ?2 WHERE id = ?3",
                params![name, now_ms(), id],
            )
            .map_err(es)?;
        if n == 0 {
            Err("playlist not found".into())
        } else {
            Ok(())
        }
    }

    pub fn delete_playlist(&self, id: i64) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(es)?;
        tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])
            .map_err(es)?;
        tx.execute("DELETE FROM playlists WHERE id = ?1", [id])
            .map_err(es)?;
        tx.commit().map_err(es)
    }

    /// Replaces the rules of a smart playlist.
    pub fn set_playlist_rules(&self, id: i64, rules: &SmartRules) -> Result<(), String> {
        rules_sql(rules, 0)?;
        let json = serde_json::to_string(rules).map_err(|e| e.to_string())?;
        let n = self
            .conn
            .execute(
                "UPDATE playlists SET rules = ?1, updated_at = ?2 WHERE id = ?3 AND rules IS NOT NULL",
                params![json, now_ms(), id],
            )
            .map_err(es)?;
        if n == 0 {
            Err("smart playlist not found".into())
        } else {
            Ok(())
        }
    }

    /// The saved rules: Err when the playlist does not exist, None for a manual playlist.
    fn playlist_rules(&self, id: i64) -> Result<Option<SmartRules>, String> {
        let row: Option<Option<String>> = self
            .conn
            .query_row("SELECT rules FROM playlists WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(es)?;
        match row {
            None => Err("playlist not found".into()),
            Some(None) => Ok(None),
            Some(Some(json)) => serde_json::from_str(&json)
                .map(Some)
                .map_err(|e| format!("damaged rules: {e}")),
        }
    }

    /// All playlists with their current sizes, by name.
    pub fn list_playlists(&self) -> Result<Vec<PlaylistInfo>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, folder_id FROM playlists ORDER BY name COLLATE NOCASE, id")
            .map_err(es)?;
        let basics: Vec<(i64, String, Option<i64>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(es)?
            .collect::<Result<_, _>>()
            .map_err(es)?;
        let mut out = Vec::new();
        for (id, name, folder_id) in basics {
            let rules = self.playlist_rules(id)?;
            let tracks = self.source_count(&Source::Playlist { id }).unwrap_or(0);
            let missing = if rules.is_none() {
                let total: i64 = self
                    .conn
                    .query_row(
                        "SELECT COUNT(*) FROM playlist_items WHERE playlist_id = ?1",
                        [id],
                        |r| r.get(0),
                    )
                    .map_err(es)?;
                total - tracks
            } else {
                0
            };
            out.push(PlaylistInfo {
                id,
                name,
                smart: rules.is_some(),
                tracks,
                missing,
                rules,
                folder_id,
            });
        }
        Ok(out)
    }

    fn folder_exists(&self, id: i64) -> Result<bool, String> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM playlist_folders WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .map_err(es)?;
        Ok(n > 0)
    }

    fn folder_parent(&self, id: i64) -> Result<Option<i64>, String> {
        self.conn
            .query_row(
                "SELECT parent_id FROM playlist_folders WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(es)?
            .ok_or_else(|| "folder not found".into())
    }

    fn next_folder_position(&self, parent_id: Option<i64>) -> Result<i64, String> {
        let n: i64 = match parent_id {
            Some(pid) => self
                .conn
                .query_row(
                    "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_folders WHERE parent_id = ?1",
                    [pid],
                    |r| r.get(0),
                )
                .map_err(es)?,
            None => self
                .conn
                .query_row(
                    "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_folders WHERE parent_id IS NULL",
                    [],
                    |r| r.get(0),
                )
                .map_err(es)?,
        };
        Ok(n)
    }

    fn would_cycle(&self, id: i64, new_parent: Option<i64>) -> Result<bool, String> {
        let mut walk = new_parent;
        while let Some(pid) = walk {
            if pid == id {
                return Ok(true);
            }
            walk = self.folder_parent(pid)?;
        }
        Ok(false)
    }

    /// All playlist folders, parents before children, then by position.
    pub fn list_playlist_folders(&self) -> Result<Vec<PlaylistFolder>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, name, parent_id, position FROM playlist_folders
                 ORDER BY parent_id IS NOT NULL, parent_id, position, id",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(PlaylistFolder {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent_id: r.get(2)?,
                    position: r.get(3)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// Creates a folder. `parent_id` must exist when given. Returns the new id.
    pub fn create_playlist_folder(
        &self,
        name: &str,
        parent_id: Option<i64>,
    ) -> Result<i64, String> {
        let name = clean_name(name)?;
        if let Some(pid) = parent_id
            && !self.folder_exists(pid)?
        {
            return Err("folder not found".into());
        }
        let position = self.next_folder_position(parent_id)?;
        self.conn
            .execute(
                "INSERT INTO playlist_folders (name, parent_id, position, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![name, parent_id, position, now_ms()],
            )
            .map_err(es)?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn rename_playlist_folder(&self, id: i64, name: &str) -> Result<(), String> {
        let name = clean_name(name)?;
        let n = self
            .conn
            .execute(
                "UPDATE playlist_folders SET name = ?1 WHERE id = ?2",
                params![name, id],
            )
            .map_err(es)?;
        if n == 0 {
            Err("folder not found".into())
        } else {
            Ok(())
        }
    }

    /// Moves a folder under another folder, or to the root when `parent_id` is `None`.
    pub fn move_playlist_folder(&self, id: i64, parent_id: Option<i64>) -> Result<(), String> {
        if !self.folder_exists(id)? {
            return Err("folder not found".into());
        }
        if let Some(pid) = parent_id {
            if pid == id {
                return Err("a folder cannot be moved into itself".into());
            }
            if !self.folder_exists(pid)? {
                return Err("folder not found".into());
            }
            if self.would_cycle(id, parent_id)? {
                return Err("a folder cannot be moved into one of its own subfolders".into());
            }
        }
        let position = self.next_folder_position(parent_id)?;
        self.conn
            .execute(
                "UPDATE playlist_folders SET parent_id = ?1, position = ?2 WHERE id = ?3",
                params![parent_id, position, id],
            )
            .map_err(es)?;
        Ok(())
    }

    /// Deletes a folder. Its playlists and subfolders move to the folder's parent (or the root)
    /// so no playlists are lost.
    pub fn delete_playlist_folder(&self, id: i64) -> Result<(), String> {
        let parent = self.folder_parent(id)?;
        let tx = self.conn.unchecked_transaction().map_err(es)?;
        tx.execute(
            "UPDATE playlists SET folder_id = ?1 WHERE folder_id = ?2",
            params![parent, id],
        )
        .map_err(es)?;
        tx.execute(
            "UPDATE playlist_folders SET parent_id = ?1 WHERE parent_id = ?2",
            params![parent, id],
        )
        .map_err(es)?;
        let n = tx
            .execute("DELETE FROM playlist_folders WHERE id = ?1", [id])
            .map_err(es)?;
        tx.commit().map_err(es)?;
        if n == 0 {
            Err("folder not found".into())
        } else {
            Ok(())
        }
    }

    /// Puts a playlist in a folder, or at the root when `folder_id` is `None`.
    pub fn set_playlist_folder(&self, id: i64, folder_id: Option<i64>) -> Result<(), String> {
        if let Some(fid) = folder_id
            && !self.folder_exists(fid)?
        {
            return Err("folder not found".into());
        }
        let n = self
            .conn
            .execute(
                "UPDATE playlists SET folder_id = ?1, updated_at = ?2 WHERE id = ?3",
                params![folder_id, now_ms(), id],
            )
            .map_err(es)?;
        if n == 0 {
            Err("playlist not found".into())
        } else {
            Ok(())
        }
    }

    /// The SQL for a playlist as a source (see the source module).
    pub(super) fn playlist_sql(&self, id: i64) -> Result<SourceSql, String> {
        Ok(match self.playlist_rules(id)? {
            None => SourceSql {
                from: "FROM playlist_items p JOIN tracks t ON t.path = p.path
                       LEFT JOIN user_data u ON u.path = t.path
                       WHERE p.playlist_id = ?1 AND COALESCE(u.hidden, 0) = 0"
                    .into(),
                order: "ORDER BY p.position".into(),
                args: vec![Sql::Integer(id)],
                extra: ", p.position",
                cap: None,
            },
            Some(rules) => {
                let mentions_hidden = rules.rules.iter().any(|r| r.field == "hidden");
                let (cond, args) = rules_sql(&rules, now_ms())?;
                let hidden = if mentions_hidden {
                    ""
                } else {
                    " AND COALESCE(u.hidden, 0) = 0"
                };
                SourceSql {
                    from: format!(
                        "FROM tracks t LEFT JOIN user_data u ON u.path = t.path WHERE ({cond}){hidden}"
                    ),
                    order: order_by(&rules.sorts),
                    args,
                    extra: "",
                    cap: rules.limit,
                }
            }
        })
    }

    fn manual_items(&self, id: i64) -> Result<Vec<String>, String> {
        match self.playlist_rules(id)? {
            Some(_) => Err("a smart playlist fills itself from its rules".into()),
            None => {
                let mut stmt = self
                    .conn
                    .prepare(
                        "SELECT path FROM playlist_items WHERE playlist_id = ?1 ORDER BY position",
                    )
                    .map_err(es)?;
                stmt.query_map([id], |r| r.get(0))
                    .map_err(es)?
                    .collect::<Result<_, _>>()
                    .map_err(es)
            }
        }
    }

    /// Writes the whole item list back with positions 0..n.
    fn store_items(&self, id: i64, items: &[String]) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(es)?;
        tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])
            .map_err(es)?;
        {
            let mut ins = tx
                .prepare_cached(
                    "INSERT INTO playlist_items (playlist_id, position, path) VALUES (?1, ?2, ?3)",
                )
                .map_err(es)?;
            for (i, p) in items.iter().enumerate() {
                ins.execute(params![id, i as i64, p]).map_err(es)?;
            }
        }
        tx.execute(
            "UPDATE playlists SET updated_at = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )
        .map_err(es)?;
        tx.commit().map_err(es)
    }

    /// Appends tracks (by path) to the end of a manual playlist.
    pub fn playlist_add(&self, id: i64, paths: &[String]) -> Result<(), String> {
        let mut items = self.manual_items(id)?;
        items.extend(paths.iter().cloned());
        self.store_items(id, &items)
    }

    /// Appends every track of a source (an album, the current search, another playlist).
    pub fn playlist_add_source(&self, id: i64, source: &Source) -> Result<usize, String> {
        let paths = self.source_paths_from(source, 0)?;
        self.playlist_add(id, &paths)?;
        Ok(paths.len())
    }

    /// Removes the entries at these positions.
    pub fn playlist_remove(&self, id: i64, positions: &[i64]) -> Result<(), String> {
        let items = self.manual_items(id)?;
        let kept: Vec<String> = items
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !positions.contains(&(*i as i64)))
            .map(|(_, p)| p)
            .collect();
        self.store_items(id, &kept)
    }

    /// Moves the entry at position "from" so it ends up at position "to".
    pub fn playlist_move(&self, id: i64, from: i64, to: i64) -> Result<(), String> {
        let mut items = self.manual_items(id)?;
        let n = items.len() as i64;
        if !(0..n).contains(&from) || !(0..n).contains(&to) {
            return Err("position out of range".into());
        }
        let item = items.remove(from as usize);
        items.insert(to as usize, item);
        self.store_items(id, &items)
    }

    /// The playlist as an extended M3U8 text.
    pub fn playlist_m3u8(&self, id: i64) -> Result<String, String> {
        let name: String = self
            .conn
            .query_row("SELECT name FROM playlists WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(es)?
            .ok_or("playlist not found")?;
        let source = Source::Playlist { id };
        let mut rows = Vec::new();
        loop {
            let page = self.source_page(&source, rows.len() as i64, 1000)?;
            if page.is_empty() {
                break;
            }
            rows.extend(page);
        }
        Ok(to_m3u8(&name, &rows))
    }
}

/// Extended M3U8 (UTF-8) with absolute paths.
pub fn to_m3u8(name: &str, rows: &[TrackRow]) -> String {
    let one_line = |s: &str| s.replace(['\r', '\n'], " ");
    let mut out = format!("#EXTM3U\n#PLAYLIST:{}\n", one_line(name));
    for t in rows {
        let secs = t.duration_ms.map_or(-1, |d| (d + 500) / 1000);
        let label = match (&t.artist, &t.title) {
            (Some(a), Some(title)) => format!("{a} - {title}"),
            (None, Some(title)) => title.clone(),
            _ => Path::new(&t.path)
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned()),
        };
        out.push_str(&format!(
            "#EXTINF:{secs},{}\n{}\n",
            one_line(&label),
            t.path
        ));
    }
    out
}

fn normal(p: &Path) -> String {
    p.canonicalize()
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/")
        .to_lowercase()
}

/// Checks where a playlist export may go and returns the final file name (".m3u8" is added when
/// missing). Refuses anything inside the music library folder.
pub fn export_destination(dest: &Path, library: Option<&Path>) -> Result<PathBuf, String> {
    match library {
        Some(root) => export_destination_in(dest, &[root.to_path_buf()]),
        None => export_destination_in(dest, &[]),
    }
}

/// Same as [`export_destination`], refusing a write inside any of the configured library roots.
pub fn export_destination_in(dest: &Path, libraries: &[PathBuf]) -> Result<PathBuf, String> {
    let mut dest = dest.to_path_buf();
    if dest.extension().is_none() {
        dest.set_extension("m3u8");
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let folder = format!("{}/", normal(parent).trim_end_matches('/'));
    for root in libraries {
        let root = format!("{}/", normal(root).trim_end_matches('/'));
        if folder.starts_with(&root) {
            return Err(
                "refusing to write into the music library folder; choose another location".into(),
            );
        }
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;

    fn track(path: &str, title: &str, artist: &str, genre: &str) -> Track {
        Track {
            path: path.into(),
            mtime: 1,
            size: 1,
            title: Some(title.into()),
            artist: Some(artist.into()),
            album: Some("Album".into()),
            genre: Some(genre.into()),
            duration_ms: Some(180_000),
            ..Track::default()
        }
    }

    fn rule(field: &str, op: Op, value: Json) -> Rule {
        Rule {
            field: field.into(),
            op,
            value,
        }
    }

    fn library() -> Db {
        let mut db = Db::open_memory().unwrap();
        db.apply(
            &[
                track("/m/a.mp3", "Alpha", "Band", "Hard Rock"),
                track("/m/b.mp3", "Beta", "Band", "Rock"),
                track("/m/c.mp3", "Gamma", "Other", "Jazz"),
                track("/m/d.mp3", "Delta 100%", "Other", "Rock & Roll"),
            ],
            &[],
        )
        .unwrap();
        db.set_rating("/m/a.mp3", Some(90)).unwrap();
        db.set_favorite("/m/a.mp3", true).unwrap();
        db.set_rating("/m/b.mp3", Some(80)).unwrap();
        db.set_favorite("/m/b.mp3", false).unwrap();
        db.set_rating("/m/c.mp3", Some(100)).unwrap();
        db.set_favorite("/m/c.mp3", true).unwrap();
        db.set_rating("/m/d.mp3", Some(60)).unwrap();
        db.set_favorite("/m/d.mp3", true).unwrap();
        db
    }

    fn titles(db: &Db, id: i64) -> Vec<String> {
        db.source_page(&Source::Playlist { id }, 0, 100)
            .unwrap()
            .into_iter()
            .map(|t| t.title.unwrap())
            .collect()
    }

    fn smart(db: &Db, rules: SmartRules) -> Vec<String> {
        let id = db.create_playlist("smart", Some(&rules)).unwrap();
        titles(db, id)
    }

    #[test]
    fn smart_rules_and_or_text_numbers_and_flags() {
        let db = library();
        // The example from the brief: favorite AND rating >= 80 AND genre contains Rock.
        let all = SmartRules {
            rules: vec![
                rule("favorite", Op::Is, Json::Bool(true)),
                rule("rating", Op::Ge, Json::from(80)),
                rule("genre", Op::Contains, Json::from("rock")),
            ],
            sorts: vec![SortKey {
                key: "title".into(),
                desc: false,
            }],
            ..SmartRules::default()
        };
        assert_eq!(
            smart(&db, all.clone()),
            ["Alpha"],
            "case-insensitive contains"
        );

        // OR: favorites, or the genre is exactly Jazz.
        let any = SmartRules {
            match_any: true,
            rules: vec![
                rule("genre", Op::Is, Json::from("JAZZ")),
                rule("rating", Op::Eq, Json::from(80)),
            ],
            sorts: vec![SortKey {
                key: "title".into(),
                desc: false,
            }],
            ..SmartRules::default()
        };
        assert_eq!(smart(&db, any), ["Beta", "Gamma"]);

        // Sort and limit: top two by rating.
        let top = SmartRules {
            rules: vec![rule("rating", Op::Gt, Json::from(0))],
            sorts: vec![SortKey {
                key: "rating".into(),
                desc: true,
            }],
            limit: Some(2),
            ..SmartRules::default()
        };
        let id = db.create_playlist("top", Some(&top)).unwrap();
        assert_eq!(titles(&db, id), ["Gamma", "Alpha"]);
        assert_eq!(
            db.source_count(&Source::Playlist { id }).unwrap(),
            2,
            "the limit caps the count"
        );
        assert_eq!(
            db.source_page(&Source::Playlist { id }, 1, 10)
                .unwrap()
                .len(),
            1,
            "and the pages"
        );
        assert_eq!(
            db.source_paths_from(&Source::Playlist { id }, 1).unwrap(),
            ["/m/a.mp3"]
        );

        // LIKE wildcards in the value are plain characters.
        let pct = SmartRules {
            rules: vec![rule("title", Op::Contains, Json::from("100%"))],
            ..SmartRules::default()
        };
        assert_eq!(smart(&db, pct), ["Delta 100%"]);
        let none = SmartRules {
            rules: vec![rule("title", Op::Contains, Json::from("%"))],
            ..SmartRules::default()
        };
        assert_eq!(
            smart(&db, none),
            ["Delta 100%"],
            "a lone % matches only a real percent sign"
        );

        // Starts / ends / not, empty rules match everything.
        let sw = SmartRules {
            rules: vec![rule("artist", Op::StartsWith, Json::from("ban"))],
            ..SmartRules::default()
        };
        assert_eq!(smart(&db, sw).len(), 2);
        let not = SmartRules {
            rules: vec![rule("genre", Op::NotContains, Json::from("rock"))],
            ..SmartRules::default()
        };
        assert_eq!(smart(&db, not), ["Gamma"]);
        assert_eq!(smart(&db, SmartRules::default()).len(), 4);
    }

    #[test]
    fn smart_rules_dates_plays_and_errors() {
        let db = library();
        db.record_play("/m/a.mp3").unwrap();
        db.record_play("/m/a.mp3").unwrap();
        db.record_skip("/m/b.mp3").unwrap();
        let played = SmartRules {
            rules: vec![
                rule("play_count", Op::Ge, Json::from(2)),
                rule("last_played", Op::InLastDays, Json::from(1)),
            ],
            ..SmartRules::default()
        };
        assert_eq!(smart(&db, played), ["Alpha"]);
        let never = SmartRules {
            rules: vec![rule("last_played", Op::NotInLastDays, Json::from(30))],
            ..SmartRules::default()
        };
        assert_eq!(
            smart(&db, never).len(),
            3,
            "never-played tracks count as not recently played"
        );
        let unrated = SmartRules {
            rules: vec![rule("skip_count", Op::Eq, Json::from(1))],
            ..SmartRules::default()
        };
        assert_eq!(smart(&db, unrated), ["Beta"]);
        let empty = SmartRules {
            rules: vec![rule("custom1", Op::IsEmpty, Json::Null)],
            ..SmartRules::default()
        };
        assert_eq!(smart(&db, empty).len(), 4);

        // Bad rules are refused when saved.
        for bad in [
            rule("nonsense", Op::Is, Json::from("x")),
            rule("rating", Op::Contains, Json::from("x")),
            rule("favorite", Op::Gt, Json::from(1)),
            rule("rating", Op::Ge, Json::from("lots")),
        ] {
            let rules = SmartRules {
                rules: vec![bad],
                ..SmartRules::default()
            };
            assert!(db.create_playlist("bad", Some(&rules)).is_err());
        }
        assert!(db.create_playlist("  ", None).is_err());
    }

    #[test]
    fn manual_playlists_edit_reorder_and_survive_rebuilds() {
        let mut db = library();
        let id = db.create_playlist("Mix", None).unwrap();
        let p = |s: &str| format!("/m/{s}.mp3");
        db.playlist_add(id, &[p("c"), p("a"), p("b")]).unwrap();
        db.playlist_add(id, &[p("a")]).unwrap();
        assert_eq!(
            titles(&db, id),
            ["Gamma", "Alpha", "Beta", "Alpha"],
            "duplicates are allowed"
        );
        let rows = db.source_page(&Source::Playlist { id }, 0, 10).unwrap();
        assert_eq!(
            rows.iter().map(|r| r.position).collect::<Vec<_>>(),
            [Some(0), Some(1), Some(2), Some(3)]
        );

        db.playlist_move(id, 0, 2).unwrap();
        assert_eq!(titles(&db, id), ["Alpha", "Beta", "Gamma", "Alpha"]);
        db.playlist_move(id, 3, 0).unwrap();
        assert_eq!(titles(&db, id), ["Alpha", "Alpha", "Beta", "Gamma"]);
        assert!(db.playlist_move(id, 0, 9).is_err());
        db.playlist_remove(id, &[0, 2]).unwrap();
        assert_eq!(titles(&db, id), ["Alpha", "Gamma"]);

        // Rename, and add a whole source (the albums here all share one album).
        db.rename_playlist(id, "Road trip").unwrap();
        let added = db
            .playlist_add_source(
                id,
                &Source::Album {
                    album_artist: "other".into(),
                    album: "album".into(),
                },
            )
            .unwrap();
        assert_eq!(added, 2);
        assert_eq!(titles(&db, id).len(), 4);

        // The file index is rebuilt from scratch; the playlist is untouched.
        let before = titles(&db, id);
        let tracks = db
            .source_paths_from(
                &Source::Library {
                    search: String::new(),
                    sorts: vec![],
                    genres: vec![],
                    artists: vec![],
                    albums: vec![],
                    show_hidden: false,
                    hidden_only: false,
                    source: String::new(),
                },
                0,
            )
            .unwrap();
        assert_eq!(tracks.len(), 4);
        db.rebuild_index().unwrap();
        assert_eq!(
            titles(&db, id),
            Vec::<String>::new(),
            "nothing to show while the index is empty"
        );
        let info = &db.list_playlists().unwrap()[0];
        assert_eq!(
            (info.tracks, info.missing),
            (0, 4),
            "entries are kept and counted as missing"
        );
        db.apply(
            &[
                track("/m/a.mp3", "Alpha", "Band", "Hard Rock"),
                track("/m/b.mp3", "Beta", "Band", "Rock"),
                track("/m/c.mp3", "Gamma", "Other", "Jazz"),
                track("/m/d.mp3", "Delta 100%", "Other", "Rock & Roll"),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(titles(&db, id), before, "same list after the rescan");
        let info = &db.list_playlists().unwrap()[0];
        assert_eq!(
            (info.name.as_str(), info.tracks, info.missing, info.smart),
            ("Road trip", 4, 0, false)
        );

        // A removed file is hidden but its place is kept.
        db.apply(&[], &["/m/a.mp3".to_string()]).unwrap();
        assert_eq!(titles(&db, id), ["Gamma", "Gamma", "Delta 100%"]);
        assert_eq!(db.list_playlists().unwrap()[0].missing, 1);

        // Smart playlists cannot be edited by hand; deleting removes everything.
        let sid = db
            .create_playlist("Smart", Some(&SmartRules::default()))
            .unwrap();
        assert!(db.playlist_add(sid, &[p("a")]).is_err());
        db.delete_playlist(id).unwrap();
        assert!(db.source_count(&Source::Playlist { id }).is_err());
        assert_eq!(db.list_playlists().unwrap().len(), 1);
    }

    #[test]
    fn m3u8_text_and_export_destination() {
        let db = library();
        let id = db.create_playlist("Fav\nmix", None).unwrap();
        db.playlist_add(id, &["/m/a.mp3".into(), "/m/c.mp3".into()])
            .unwrap();
        let text = db.playlist_m3u8(id).unwrap();
        assert_eq!(
            text,
            "#EXTM3U\n#PLAYLIST:Fav mix\n#EXTINF:180,Band - Alpha\n/m/a.mp3\n#EXTINF:180,Other - Gamma\n/m/c.mp3\n"
        );

        let base = std::env::temp_dir().join(format!("tunecraft-export-{}", std::process::id()));
        let library = base.join("Music");
        let elsewhere = base.join("Documents");
        std::fs::create_dir_all(library.join("Album")).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let ok = export_destination(&elsewhere.join("mix"), Some(&library)).unwrap();
        assert_eq!(ok.extension().unwrap(), "m3u8", "the extension is added");
        assert!(export_destination(&library.join("mix.m3u8"), Some(&library)).is_err());
        assert!(
            export_destination(&library.join("Album").join("mix.m3u8"), Some(&library)).is_err()
        );
        let sibling = base.join("Music2");
        std::fs::create_dir_all(&sibling).unwrap();
        assert!(
            export_destination(&sibling.join("mix.m3u8"), Some(&library)).is_ok(),
            "a similar name is not inside"
        );
        assert!(
            export_destination(&library.join("x.m3u8"), None).is_ok(),
            "no library chosen yet"
        );
        std::fs::remove_dir_all(base).ok();
    }

    #[test]
    fn playlist_folders_nest_move_and_delete_without_losing_playlists() {
        let db = library();
        let mix = db.create_playlist("Mix", None).unwrap();
        let jazz = db.create_playlist("Jazz", None).unwrap();
        let road = db.create_playlist_folder("Road", None).unwrap();
        let discs = db.create_playlist_folder("Discs", Some(road)).unwrap();
        db.set_playlist_folder(mix, Some(road)).unwrap();
        db.set_playlist_folder(jazz, Some(discs)).unwrap();

        let folders = db.list_playlist_folders().unwrap();
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].name, "Road");
        assert_eq!(folders[1].parent_id, Some(road));

        let listed = db.list_playlists().unwrap();
        assert_eq!(
            listed.iter().find(|p| p.id == mix).unwrap().folder_id,
            Some(road)
        );
        assert_eq!(
            listed.iter().find(|p| p.id == jazz).unwrap().folder_id,
            Some(discs)
        );

        db.rename_playlist_folder(road, "Trips").unwrap();
        assert_eq!(db.list_playlist_folders().unwrap()[0].name, "Trips");

        assert!(db.move_playlist_folder(road, Some(discs)).is_err());
        db.move_playlist_folder(discs, None).unwrap();
        assert_eq!(
            db.list_playlist_folders()
                .unwrap()
                .into_iter()
                .find(|f| f.id == discs)
                .unwrap()
                .parent_id,
            None
        );

        db.delete_playlist_folder(discs).unwrap();
        let listed = db.list_playlists().unwrap();
        assert_eq!(listed.len(), 2, "playlists survive a folder delete");
        assert_eq!(
            listed.iter().find(|p| p.id == jazz).unwrap().folder_id,
            None,
            "a playlist in a deleted root folder returns to the root"
        );

        db.set_playlist_folder(mix, None).unwrap();
        assert_eq!(
            db.list_playlists()
                .unwrap()
                .into_iter()
                .find(|p| p.id == mix)
                .unwrap()
                .folder_id,
            None
        );
        assert!(db.create_playlist_folder("  ", None).is_err());
        assert!(db.set_playlist_folder(mix, Some(999)).is_err());
    }

    #[test]
    fn deleting_a_parent_folder_reparents_children() {
        let db = library();
        let parent = db.create_playlist_folder("Parent", None).unwrap();
        let child = db.create_playlist_folder("Child", Some(parent)).unwrap();
        let pl = db.create_playlist("Keep", None).unwrap();
        db.set_playlist_folder(pl, Some(child)).unwrap();
        db.delete_playlist_folder(parent).unwrap();
        let folders = db.list_playlist_folders().unwrap();
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].id, child);
        assert_eq!(folders[0].parent_id, None);
        assert_eq!(
            db.list_playlists().unwrap()[0].folder_id,
            Some(child),
            "the playlist stays in the child folder"
        );
    }

    #[test]
    fn migration_10_adds_playlist_folders() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        for sql in &crate::db::MIGRATIONS[..9] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 9i64).unwrap();
        conn.execute(
            "INSERT INTO playlists (name, created_at, updated_at) VALUES ('Old', 1, 1)",
            [],
        )
        .unwrap();
        let db = Db::migrate(conn).unwrap();
        let v: i64 = db
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v as usize, crate::db::MIGRATIONS.len());
        let playlists = db.list_playlists().unwrap();
        assert_eq!(playlists[0].name, "Old");
        assert_eq!(playlists[0].folder_id, None);
        let id = db.create_playlist_folder("New", None).unwrap();
        db.set_playlist_folder(playlists[0].id, Some(id)).unwrap();
        assert_eq!(db.list_playlists().unwrap()[0].folder_id, Some(id));
    }
}
