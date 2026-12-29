//! SSDP (Simple Service Discovery Protocol) for the UPnP MediaServer.
//!
//! Discovery uses UDP multicast 239.255.255.250:1900. Messages are formatted here so unit
//! tests never need a real network device. Binding port 1900 can fail when another SSDP
//! stack already owns it; HTTP still serves in that case and Settings shows the error.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};

use super::super::Shared;

pub const SSDP_ADDR: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
pub const SSDP_PORT: u16 = 1900;

const NT_ROOT: &str = "upnp:rootdevice";
const NT_DEVICE: &str = "urn:schemas-upnp-org:device:MediaServer:1";
const NT_CDS: &str = "urn:schemas-upnp-org:service:ContentDirectory:1";
const NT_CMS: &str = "urn:schemas-upnp-org:service:ConnectionManager:1";

pub fn uuid_nt(uuid: &str) -> String {
    format!("uuid:{uuid}")
}

/// Alive / byebye NOTIFY body.
pub fn notify(nts: &str, nt: &str, usn: &str, location: &str, server: &str) -> String {
    format!(
        "NOTIFY * HTTP/1.1\r\n\
         HOST: 239.255.255.250:1900\r\n\
         CACHE-CONTROL: max-age=1800\r\n\
         LOCATION: {location}\r\n\
         NT: {nt}\r\n\
         NTS: {nts}\r\n\
         SERVER: {server}\r\n\
         USN: {usn}\r\n\
         \r\n"
    )
}

/// M-SEARCH response.
pub fn msearch_response(st: &str, usn: &str, location: &str, server: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\n\
         CACHE-CONTROL: max-age=1800\r\n\
         EXT:\r\n\
         LOCATION: {location}\r\n\
         SERVER: {server}\r\n\
         ST: {st}\r\n\
         USN: {usn}\r\n\
         \r\n"
    )
}

pub fn announcements(uuid: &str, location: &str, server: &str, alive: bool) -> Vec<String> {
    let nts = if alive { "ssdp:alive" } else { "ssdp:byebye" };
    let uuid_nt = uuid_nt(uuid);
    let pairs = [
        (NT_ROOT, format!("{uuid_nt}::{NT_ROOT}")),
        (uuid_nt.as_str(), uuid_nt.clone()),
        (NT_DEVICE, format!("{uuid_nt}::{NT_DEVICE}")),
        (NT_CDS, format!("{uuid_nt}::{NT_CDS}")),
        (NT_CMS, format!("{uuid_nt}::{NT_CMS}")),
    ];
    pairs
        .iter()
        .map(|(nt, usn)| notify(nts, nt, usn, location, server))
        .collect()
}

pub fn match_search(st: &str, uuid: &str) -> Vec<(String, String)> {
    let uuid_nt = uuid_nt(uuid);
    let all = [
        ("ssdp:all", format!("{uuid_nt}::{NT_ROOT}")),
        (NT_ROOT, format!("{uuid_nt}::{NT_ROOT}")),
        (uuid_nt.as_str(), uuid_nt.clone()),
        (NT_DEVICE, format!("{uuid_nt}::{NT_DEVICE}")),
        (NT_CDS, format!("{uuid_nt}::{NT_CDS}")),
        (NT_CMS, format!("{uuid_nt}::{NT_CMS}")),
    ];
    if st == "ssdp:all" {
        return all
            .iter()
            .skip(1)
            .map(|(st, usn)| ((*st).to_string(), usn.clone()))
            .collect();
    }
    all.iter()
        .filter(|(want, _)| *want == st)
        .map(|(st, usn)| ((*st).to_string(), usn.clone()))
        .collect()
}

fn bind_ssdp(port: u16) -> Result<UdpSocket, String> {
    let socket =
        Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).map_err(|e| e.to_string())?;
    socket.set_reuse_address(true).map_err(|e| e.to_string())?;
    socket
        .bind(&SocketAddr::from(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)).into())
        .map_err(|e| format!("SSDP bind :{port}: {e}"))?;
    socket
        .set_multicast_loop_v4(true)
        .map_err(|e| e.to_string())?;
    socket
        .join_multicast_v4(&SSDP_ADDR, &Ipv4Addr::UNSPECIFIED)
        .map_err(|e| format!("SSDP join: {e}"))?;
    socket
        .set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(|e| e.to_string())?;
    Ok(socket.into())
}

pub struct Ssdp {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub error: Option<String>,
}

impl Ssdp {
    pub fn start(shared: Arc<Shared>, port: u16) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        match bind_ssdp(port) {
            Err(e) => Self {
                stop,
                thread: None,
                error: Some(e),
            },
            Ok(sock) => {
                let stop2 = stop.clone();
                let thread = std::thread::Builder::new()
                    .name("tunecraft-ssdp".into())
                    .spawn(move || run(sock, shared, stop2, port))
                    .ok();
                Self {
                    stop,
                    thread,
                    error: None,
                }
            }
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Ssdp {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(sock: UdpSocket, shared: Arc<Shared>, stop: Arc<AtomicBool>, port: u16) {
    let dest = SocketAddr::from(SocketAddrV4::new(SSDP_ADDR, port));
    let mut last_alive = std::time::Instant::now() - Duration::from_secs(60);
    let mut buf = [0u8; 2048];
    while !stop.load(Ordering::SeqCst) {
        let (uuid, location, server) = shared.ssdp_ids();
        if last_alive.elapsed() > Duration::from_secs(30) {
            for msg in announcements(&uuid, &location, &server, true) {
                let _ = sock.send_to(msg.as_bytes(), dest);
            }
            last_alive = std::time::Instant::now();
        }
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            let text = String::from_utf8_lossy(&buf[..n]);
            if text.starts_with("M-SEARCH") {
                let st = header_value(&text, "ST").unwrap_or_default();
                for (st, usn) in match_search(&st, &uuid) {
                    let reply = msearch_response(&st, &usn, &location, &server);
                    let _ = sock.send_to(reply.as_bytes(), from);
                }
            }
        }
    }
    let (uuid, location, server) = shared.ssdp_ids();
    for msg in announcements(&uuid, &location, &server, false) {
        let _ = sock.send_to(msg.as_bytes(), dest);
    }
}

fn header_value(msg: &str, name: &str) -> Option<String> {
    for line in msg.lines() {
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case(name)
        {
            return Some(v.trim().trim_matches('"').to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notify_and_msearch_have_required_headers() {
        let alive = notify(
            "ssdp:alive",
            NT_DEVICE,
            "uuid:abc::urn:schemas-upnp-org:device:MediaServer:1",
            "http://192.168.1.2:8200/description.xml",
            "TuneCraft/0.0.1 UPnP/1.0 TuneCraft/0.0.1",
        );
        assert!(alive.starts_with("NOTIFY * HTTP/1.1"));
        assert!(alive.contains("NTS: ssdp:alive"));
        assert!(alive.contains("LOCATION: http://192.168.1.2:8200/description.xml"));
        let bye = announcements("abc", "http://x/description.xml", "TuneCraft", false);
        assert!(bye.iter().all(|m| m.contains("ssdp:byebye")));
        let hits = match_search("ssdp:all", "abc");
        assert!(hits.len() >= 4);
        let resp = msearch_response(NT_CDS, "uuid:abc::cds", "http://x/d.xml", "TuneCraft");
        assert!(resp.contains("ST: urn:schemas-upnp-org:service:ContentDirectory:1"));
    }
}
