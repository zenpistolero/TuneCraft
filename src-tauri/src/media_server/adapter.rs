//! Pluggable media-server adapters. Each adapter speaks one protocol (DLNA, OpenSubsonic, …)
//! and shares the library and stream service owned by the manager.

use serde::Serialize;

/// What an adapter can do, shown in Settings and `/v1/media-server/status`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub browse: bool,
    pub search: bool,
    pub stream: bool,
    pub transcode: bool,
    pub write_user_data: bool,
}

/// Live status of one adapter.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AdapterStatus {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub port: u16,
    pub discovery: String,
    pub error: Option<String>,
    pub capabilities: Capabilities,
}

/// One protocol front-end. Start and stop must be safe to call more than once.
pub trait MediaServerAdapter: Send {
    fn id(&self) -> &'static str;
    fn name(&self) -> &str;
    fn port(&self) -> u16;
    fn capabilities(&self) -> Capabilities;
    fn start(&mut self) -> Result<(), String>;
    fn stop(&mut self);
    fn status(&self) -> AdapterStatus;
}
