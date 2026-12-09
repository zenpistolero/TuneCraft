//! Database: SQLite storage and search (stub).
//!
//! Planned ownership of this module (rusqlite):
//! - schema and migrations for tracks, albums, artists, playlists, play counts
//! - fast sorted/filtered queries and full-text search (FTS5) for 100k+ track libraries
//! - smart-playlist rule evaluation
//!
//! The database is a cache of the files plus data files cannot hold. Deleting it must never lose music.
