//! Column browser: distinct Genre, Artist and Album values for the songs view.
//!
//! Queries run in SQLite (with the case-insensitive indexes from the schema) so a 150,000-track
//! library never loads every row into the UI. Empty tags are returned as "" and shown as
//! "(No genre)" and the like.

use rusqlite::types::Value;
use serde::Deserialize;

use super::{Db, fts_query};

/// What the songs table and the column browser currently have selected.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct BrowserFilter {
    pub search: String,
    pub genres: Vec<String>,
    pub artists: Vec<String>,
    pub albums: Vec<String>,
}

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

/// SQL FROM/WHERE and bound values for a library list with optional search and browser filters.
pub fn library_from(filter: &BrowserFilter) -> (String, Vec<Value>) {
    let mut args: Vec<Value> = Vec::new();
    let mut sql = String::from("FROM tracks t LEFT JOIN user_data u ON u.path = t.path");
    let mut clauses: Vec<String> = Vec::new();
    if let Some(q) = fts_query(&filter.search) {
        sql.push_str(" JOIN tracks_fts ON tracks_fts.rowid = t.id");
        clauses.push("tracks_fts MATCH ?".into());
        args.push(Value::Text(q));
    }
    push_in(&mut clauses, &mut args, "t.genre", &filter.genres);
    push_in(&mut clauses, &mut args, "t.artist", &filter.artists);
    push_in(&mut clauses, &mut args, "t.album", &filter.albums);
    if !clauses.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&clauses.join(" AND "));
    }
    (sql, args)
}

fn push_in(clauses: &mut Vec<String>, args: &mut Vec<Value>, column: &str, values: &[String]) {
    if values.is_empty() {
        return;
    }
    let mut parts = Vec::new();
    for v in values {
        if v.is_empty() {
            parts.push(format!("({column} IS NULL OR {column} = '')"));
        } else {
            parts.push(format!("{column} = ? COLLATE NOCASE"));
            args.push(Value::Text(v.clone()));
        }
    }
    clauses.push(format!("({})", parts.join(" OR ")));
}

impl Db {
    /// Distinct values of `column` (`genre`, `artist` or `album`) under the current filter.
    /// The column being listed is not itself filtered, so the user can still pick another value.
    pub fn browser_values(
        &self,
        column: &str,
        filter: &BrowserFilter,
    ) -> Result<Vec<String>, String> {
        let (expr, skip) = match column {
            "genre" => ("COALESCE(t.genre, '')", "genres"),
            "artist" => ("COALESCE(t.artist, '')", "artists"),
            "album" => ("COALESCE(t.album, '')", "albums"),
            _ => return Err("column must be genre, artist or album".into()),
        };
        let mut scoped = filter.clone();
        match skip {
            "genres" => scoped.genres.clear(),
            "artists" => scoped.artists.clear(),
            _ => scoped.albums.clear(),
        }
        // Genre filters artists and albums; artist filters albums. Keep the parent filters.
        if column == "artist" {
            scoped.albums.clear();
        }
        if column == "genre" {
            scoped.artists.clear();
            scoped.albums.clear();
        }
        let (from, args) = library_from(&scoped);
        let sql = format!("SELECT DISTINCT {expr} {from} ORDER BY {expr} COLLATE NOCASE");
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(0))
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;

    fn track(path: &str, title: &str, artist: &str, album: &str, genre: &str) -> Track {
        Track {
            path: path.into(),
            mtime: 1,
            size: 1,
            title: Some(title.into()),
            artist: Some(artist.into()),
            album: Some(album.into()),
            genre: Some(genre.into()),
            ..Track::default()
        }
    }

    #[test]
    fn browser_filters_cascade_and_search_composes() {
        let mut db = Db::open_memory().unwrap();
        db.apply(
            &[
                track("/m/1", "A", "Alpha", "One", "Rock"),
                track("/m/2", "B", "Alpha", "Two", "Rock"),
                track("/m/3", "C", "Beta", "Three", "Jazz"),
                track("/m/4", "D", "Beta", "Four", "Jazz"),
            ],
            &[],
        )
        .unwrap();
        let all = BrowserFilter::default();
        assert_eq!(db.browser_values("genre", &all).unwrap(), ["Jazz", "Rock"]);
        assert_eq!(
            db.browser_values("artist", &all).unwrap(),
            ["Alpha", "Beta"]
        );

        let rock = BrowserFilter {
            genres: vec!["Rock".into()],
            ..BrowserFilter::default()
        };
        assert_eq!(db.browser_values("artist", &rock).unwrap(), ["Alpha"]);
        assert_eq!(db.browser_values("album", &rock).unwrap(), ["One", "Two"]);
        let (from, args) = library_from(&rock);
        let n: i64 = db
            .conn
            .query_row(
                &format!("SELECT COUNT(*) {from}"),
                rusqlite::params_from_iter(args),
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 2);

        let search = BrowserFilter {
            search: "beta".into(),
            genres: vec!["Jazz".into()],
            artists: vec!["Beta".into()],
            albums: vec!["Three".into()],
        };
        let (from, args) = library_from(&search);
        let n: i64 = db
            .conn
            .query_row(
                &format!("SELECT COUNT(*) {from}"),
                rusqlite::params_from_iter(args),
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }
}
