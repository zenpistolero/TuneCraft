//! A "source" is anything shown as a list of tracks: the library (with a search and sort), one
//! album, or a playlist. The UI, and later the local API, ask a source for its count, a page of
//! rows, or the paths to play, so every list works the same way.

use rusqlite::params_from_iter;
use rusqlite::types::Value;
use serde::Deserialize;

use super::albums::ALBUM_KEY;
use super::browser::{BrowserFilter, library_from};
use super::{COLS, Db, SortKey, TrackRow, order_by, row_to_track};

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Source {
    /// The songs table: optional search, sort keys, and column-browser filters.
    Library {
        #[serde(default)]
        search: String,
        #[serde(default)]
        sorts: Vec<SortKey>,
        #[serde(default)]
        genres: Vec<String>,
        #[serde(default)]
        artists: Vec<String>,
        #[serde(default)]
        albums: Vec<String>,
        #[serde(default)]
        show_hidden: bool,
        #[serde(default)]
        hidden_only: bool,
        #[serde(default)]
        source: String,
    },
    /// One album, in disc and track order.
    Album { album_artist: String, album: String },
    /// A manual or smart playlist.
    Playlist { id: i64 },
}

/// The SQL behind a source.
pub(super) struct SourceSql {
    /// FROM and WHERE clauses; the track table is "t", user data is "u".
    pub from: String,
    pub order: String,
    pub args: Vec<Value>,
    /// Extra selected column after the standard ones (the playlist position).
    pub extra: &'static str,
    /// Smart playlists can cap how many tracks they hold.
    pub cap: Option<i64>,
}

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

impl Db {
    fn source_sql(&self, source: &Source) -> Result<SourceSql, String> {
        Ok(match source {
            Source::Library {
                search,
                sorts,
                genres,
                artists,
                albums,
                show_hidden,
                hidden_only,
                source,
            } => {
                let (from, args) = library_from(&BrowserFilter {
                    search: search.clone(),
                    genres: genres.clone(),
                    artists: artists.clone(),
                    albums: albums.clone(),
                    show_hidden: *show_hidden,
                    hidden_only: *hidden_only,
                    source: source.clone(),
                });
                SourceSql {
                    from,
                    order: order_by(sorts),
                    args,
                    extra: "",
                    cap: None,
                }
            }
            Source::Album { album_artist, album } => SourceSql {
                from: format!(
                    "FROM tracks t LEFT JOIN user_data u ON u.path = t.path
                     WHERE {ALBUM_KEY} = ?1 COLLATE NOCASE AND t.album = ?2 COLLATE NOCASE
                       AND COALESCE(u.hidden, 0) = 0"
                ),
                order: "ORDER BY COALESCE(t.disc_no, 1), COALESCE(t.track_no, 9999), t.path COLLATE NOCASE".into(),
                args: vec![Value::Text(album_artist.clone()), Value::Text(album.clone())],
                extra: "",
                cap: None,
            },
            Source::Playlist { id } => self.playlist_sql(*id)?,
        })
    }

    /// Number of tracks in the source.
    pub fn source_count(&self, source: &Source) -> Result<i64, String> {
        let q = self.source_sql(source)?;
        let n: i64 = self
            .conn
            .query_row(
                &format!("SELECT COUNT(*) {}", q.from),
                params_from_iter(q.args),
                |r| r.get(0),
            )
            .map_err(es)?;
        Ok(q.cap.map_or(n, |c| n.min(c)))
    }

    /// One page of rows. Playlist rows carry their position in the playlist.
    pub fn source_page(
        &self,
        source: &Source,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<TrackRow>, String> {
        let q = self.source_sql(source)?;
        let limit = q.cap.map_or(limit, |c| limit.min((c - offset).max(0)));
        if limit <= 0 {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT {COLS}{} {} {} LIMIT {limit} OFFSET {offset}",
            q.extra, q.from, q.order
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map(params_from_iter(q.args), row_to_track)
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// File paths from row "offset" to the end, in source order (for "play from here").
    pub fn source_paths_from(&self, source: &Source, offset: i64) -> Result<Vec<String>, String> {
        let q = self.source_sql(source)?;
        let limit = q.cap.map_or(-1, |c| (c - offset).max(0));
        let sql = format!(
            "SELECT t.path {} {} LIMIT {limit} OFFSET {offset}",
            q.from, q.order
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map(params_from_iter(q.args), |r| r.get(0))
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::SmartRules;

    /// The JSON the UI sends must parse (field names are camelCase, operators snake_case).
    #[test]
    fn ui_json_shapes_parse() {
        let lib: Source = serde_json::from_str(
            r#"{"kind":"library","search":"abc","sorts":[{"key":"title","desc":true}]}"#,
        )
        .unwrap();
        assert_eq!(
            lib,
            Source::Library {
                search: "abc".into(),
                sorts: vec![SortKey {
                    key: "title".into(),
                    desc: true
                }],
                genres: vec![],
                artists: vec![],
                albums: vec![],
                show_hidden: false,
                hidden_only: false,
                source: String::new(),
            }
        );
        let album: Source =
            serde_json::from_str(r#"{"kind":"album","albumArtist":"A","album":"B"}"#).unwrap();
        assert_eq!(
            album,
            Source::Album {
                album_artist: "A".into(),
                album: "B".into()
            }
        );
        let list: Source = serde_json::from_str(r#"{"kind":"playlist","id":7}"#).unwrap();
        assert_eq!(list, Source::Playlist { id: 7 });
        let bare: Source = serde_json::from_str(r#"{"kind":"library"}"#).unwrap();
        assert!(matches!(bare, Source::Library { .. }));

        let rules: SmartRules = serde_json::from_str(
            r#"{"matchAny":true,"rules":[{"field":"rating","op":"ge","value":80},{"field":"last_played","op":"not_in_last_days","value":30}],"sorts":[{"key":"rating","desc":true}],"limit":25}"#,
        )
        .unwrap();
        assert!(rules.match_any && rules.rules.len() == 2 && rules.limit == Some(25));
        let back = serde_json::to_value(&rules).unwrap();
        assert_eq!(back["matchAny"], true, "saved and shown in the same shape");
    }
}
