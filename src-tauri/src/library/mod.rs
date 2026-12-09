//! Library: finding and tracking music on disk (stub).
//!
//! Planned ownership of this module:
//! - add/remove watched folders; background scan and incremental rescan
//! - file watching (notify) with debouncing
//! - tolerance for offline drives: missing files are marked unavailable, never dropped
//! - import of iTunes / Apple Music library XML (play counts, ratings, playlists)
//!
//! This module only reads user files. It must never modify them.
