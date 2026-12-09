//! Tags: reading and writing metadata and cover art (stub).
//!
//! Planned ownership of this module (lofty):
//! - read tags and embedded art for all supported formats, including multi-value fields
//! - handle rating styles from different taggers
//! - **write path:** build a plan (per-file before/after), preview it, apply only after
//!   confirmation, keep a backup or undo journal, and support undo of any batch
//!
//! Nothing here may write to a file outside the plan → preview → confirm → undo flow.
