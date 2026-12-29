//! DLNA / UPnP AV MediaServer adapter: SSDP discovery plus ContentDirectory and
//! ConnectionManager on the shared HTTP port.

use std::sync::Arc;

use super::adapter::{AdapterStatus, Capabilities, MediaServerAdapter};
use super::http::Reply;
use super::{Shared, xml_escape};
use browse::{browse, search};
use ssdp::Ssdp;
use xml::{
    cds_scpd, cms_scpd, device_description, protocol_info, soap_action, soap_arg, soap_fault,
    soap_response,
};

pub mod browse;
pub mod ssdp;
pub mod xml;

pub struct DlnaAdapter {
    running: bool,
    port: u16,
    ssdp: Option<Ssdp>,
    error: Option<String>,
    shared: Option<Arc<Shared>>,
}

impl DlnaAdapter {
    pub fn new() -> Self {
        Self {
            running: false,
            port: 0,
            ssdp: None,
            error: None,
            shared: None,
        }
    }

    pub fn attach(&mut self, shared: Arc<Shared>, port: u16) {
        self.shared = Some(shared);
        self.port = port;
    }
}

impl Default for DlnaAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaServerAdapter for DlnaAdapter {
    fn id(&self) -> &'static str {
        "dlna"
    }
    fn name(&self) -> &str {
        "DLNA / UPnP AV"
    }
    fn port(&self) -> u16 {
        self.port
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            browse: true,
            search: true,
            stream: true,
            transcode: false,
            write_user_data: false,
        }
    }
    fn start(&mut self) -> Result<(), String> {
        let Some(shared) = self.shared.clone() else {
            return Err("DLNA adapter is not attached".into());
        };
        let ssdp_port = shared
            .config
            .lock()
            .map(|c| c.ssdp_port)
            .unwrap_or(ssdp::SSDP_PORT);
        let ssdp = Ssdp::start(shared, ssdp_port);
        self.error = ssdp.error.clone();
        self.ssdp = Some(ssdp);
        self.running = true;
        Ok(())
    }
    fn stop(&mut self) {
        if let Some(mut s) = self.ssdp.take() {
            s.stop();
        }
        self.running = false;
    }
    fn status(&self) -> AdapterStatus {
        AdapterStatus {
            id: self.id().into(),
            name: self.name().into(),
            running: self.running,
            port: self.port,
            discovery: if self.ssdp.as_ref().is_some_and(|s| s.error.is_none()) {
                "ssdp".into()
            } else {
                "http-only".into()
            },
            error: self.error.clone(),
            capabilities: self.capabilities(),
        }
    }
}

pub fn handle(
    shared: &Shared,
    method: &str,
    path: &str,
    raw_headers: &std::collections::HashMap<String, String>,
    body: &[u8],
) -> Option<Reply> {
    if !shared.config.lock().map(|c| c.dlna).unwrap_or(false) {
        return None;
    }
    match (method, path) {
        ("GET", "/description.xml") | ("GET", "/device.xml") => {
            let cfg = shared.config.lock().ok()?;
            Some(Reply::text(
                200,
                "text/xml; charset=utf-8",
                device_description(&cfg.friendly_name, &shared.uuid),
            ))
        }
        ("GET", "/cds.xml") => Some(Reply::text(200, "text/xml; charset=utf-8", cds_scpd())),
        ("GET", "/cms.xml") => Some(Reply::text(200, "text/xml; charset=utf-8", cms_scpd())),
        ("POST", "/ctl/ContentDirectory") => Some(cds(shared, raw_headers, body)),
        ("POST", "/ctl/ConnectionManager") => Some(cms(raw_headers, body)),
        ("POST", "/evt/ContentDirectory")
        | ("POST", "/evt/ConnectionManager")
        | ("SUBSCRIBE", _)
        | ("UNSUBSCRIBE", _) => Some(Reply::empty(200)),
        _ => None,
    }
}

fn cds(shared: &Shared, headers: &std::collections::HashMap<String, String>, body: &[u8]) -> Reply {
    let text = String::from_utf8_lossy(body);
    let action = soap_action(headers.get("soapaction").map(String::as_str), &text);
    let db = match shared.db() {
        Ok(db) => db,
        Err(e) => return Reply::text(500, "text/xml", soap_fault(&e)),
    };
    let filter = shared.filter();
    let base = shared.base_url();
    match action.as_str() {
        "Browse" => {
            let object_id = soap_arg(&text, "ObjectID").unwrap_or_else(|| "0".into());
            let flag =
                soap_arg(&text, "BrowseFlag").unwrap_or_else(|| "BrowseDirectChildren".into());
            let start = soap_arg(&text, "StartingIndex")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let count = soap_arg(&text, "RequestedCount")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            match browse(&db, filter, &object_id, &flag, start, count, &base) {
                Ok(out) => {
                    let inner = format!(
                        "<Result>{}</Result><NumberReturned>{}</NumberReturned><TotalMatches>{}</TotalMatches><UpdateID>1</UpdateID>",
                        xml_escape(&out.result),
                        out.returned,
                        out.total
                    );
                    Reply::text(
                        200,
                        "text/xml; charset=utf-8",
                        soap_response("ContentDirectory", "Browse", &inner),
                    )
                }
                Err(e) => Reply::text(500, "text/xml", soap_fault(&e)),
            }
        }
        "Search" => {
            let criteria = soap_arg(&text, "SearchCriteria").unwrap_or_default();
            let start = soap_arg(&text, "StartingIndex")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let count = soap_arg(&text, "RequestedCount")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            match search(&db, filter, &criteria, start, count, &base) {
                Ok(out) => {
                    let inner = format!(
                        "<Result>{}</Result><NumberReturned>{}</NumberReturned><TotalMatches>{}</TotalMatches><UpdateID>1</UpdateID>",
                        xml_escape(&out.result),
                        out.returned,
                        out.total
                    );
                    Reply::text(
                        200,
                        "text/xml; charset=utf-8",
                        soap_response("ContentDirectory", "Search", &inner),
                    )
                }
                Err(e) => Reply::text(500, "text/xml", soap_fault(&e)),
            }
        }
        "GetSearchCapabilities" => Reply::text(
            200,
            "text/xml; charset=utf-8",
            soap_response(
                "ContentDirectory",
                "GetSearchCapabilities",
                "<SearchCaps>dc:title,upnp:artist,upnp:album,upnp:genre</SearchCaps>",
            ),
        ),
        "GetSortCapabilities" => Reply::text(
            200,
            "text/xml; charset=utf-8",
            soap_response(
                "ContentDirectory",
                "GetSortCapabilities",
                "<SortCaps>dc:title,upnp:artist,upnp:album</SortCaps>",
            ),
        ),
        "GetSystemUpdateID" => Reply::text(
            200,
            "text/xml; charset=utf-8",
            soap_response("ContentDirectory", "GetSystemUpdateID", "<Id>1</Id>"),
        ),
        _ => Reply::text(
            500,
            "text/xml",
            soap_fault("unknown ContentDirectory action"),
        ),
    }
}

fn cms(headers: &std::collections::HashMap<String, String>, body: &[u8]) -> Reply {
    let text = String::from_utf8_lossy(body);
    let action = soap_action(headers.get("soapaction").map(String::as_str), &text);
    match action.as_str() {
        "GetProtocolInfo" => {
            let inner = format!(
                "<Source>{}</Source><Sink></Sink>",
                xml_escape(protocol_info())
            );
            Reply::text(
                200,
                "text/xml; charset=utf-8",
                soap_response("ConnectionManager", "GetProtocolInfo", &inner),
            )
        }
        "GetCurrentConnectionIDs" => Reply::text(
            200,
            "text/xml; charset=utf-8",
            soap_response(
                "ConnectionManager",
                "GetCurrentConnectionIDs",
                "<ConnectionIDs>0</ConnectionIDs>",
            ),
        ),
        "GetCurrentConnectionInfo" => Reply::text(
            200,
            "text/xml; charset=utf-8",
            soap_response(
                "ConnectionManager",
                "GetCurrentConnectionInfo",
                "<RcsID>-1</RcsID><AVTransportID>-1</AVTransportID><ProtocolInfo></ProtocolInfo><PeerConnectionManager></PeerConnectionManager><PeerConnectionID>-1</PeerConnectionID><Direction>Output</Direction><Status>OK</Status>",
            ),
        ),
        _ => Reply::text(
            500,
            "text/xml",
            soap_fault("unknown ConnectionManager action"),
        ),
    }
}
