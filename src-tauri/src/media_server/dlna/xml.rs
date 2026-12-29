//! Device and service description XML, plus DIDL-Lite.
//!
//! DLNA guidelines followed here (Samsung, LG, Sony, VLC, BubbleUPnP, Kodi):
//! - Device type is MediaServer:1 with ContentDirectory and ConnectionManager.
//! - DIDL uses the standard namespaces and `dc:title`.
//! - Each track has a `res` with `protocolInfo` `http-get:*:MIME:DLNA.ORG_OP=01;DLNA.ORG_FLAGS=…`
//!   so clients know Range (byte seek) is supported.
//! - Duration is `H:MM:SS.mmm`. Album art is an HTTP URL on this server, never a Suno URL.
//! - `restricted="1"` so control points do not try to edit the library.

use crate::db::TrackRow;

use super::super::http::percent_encode;

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn device_description(friendly: &str, uuid: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<root xmlns="urn:schemas-upnp-org:device-1-0" xmlns:dlna="urn:schemas-dlna-org:device-1-0">
  <specVersion><major>1</major><minor>0</minor></specVersion>
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaServer:1</deviceType>
    <friendlyName>{name}</friendlyName>
    <manufacturer>TuneCraft</manufacturer>
    <manufacturerURL>https://github.com/zenpistolero/TuneCraft</manufacturerURL>
    <modelDescription>TuneCraft media server</modelDescription>
    <modelName>TuneCraft</modelName>
    <modelNumber>0.0.1</modelNumber>
    <UDN>uuid:{uuid}</UDN>
    <dlna:X_DLNADOC>DMS-1.50</dlna:X_DLNADOC>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:ContentDirectory:1</serviceType>
        <serviceId>urn:upnp-org:serviceId:ContentDirectory</serviceId>
        <SCPDURL>/cds.xml</SCPDURL>
        <controlURL>/ctl/ContentDirectory</controlURL>
        <eventSubURL>/evt/ContentDirectory</eventSubURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType>
        <serviceId>urn:upnp-org:serviceId:ConnectionManager</serviceId>
        <SCPDURL>/cms.xml</SCPDURL>
        <controlURL>/ctl/ConnectionManager</controlURL>
        <eventSubURL>/evt/ConnectionManager</eventSubURL>
      </service>
    </serviceList>
  </device>
</root>
"#,
        name = escape(friendly)
    )
}

pub fn cds_scpd() -> &'static str {
    r#"<?xml version="1.0" encoding="utf-8"?>
<scpd xmlns="urn:schemas-upnp-org:service-1-0">
  <specVersion><major>1</major><minor>0</minor></specVersion>
  <actionList>
    <action><name>Browse</name>
      <argumentList>
        <argument><name>ObjectID</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_ObjectID</relatedStateVariable></argument>
        <argument><name>BrowseFlag</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_BrowseFlag</relatedStateVariable></argument>
        <argument><name>Filter</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_Filter</relatedStateVariable></argument>
        <argument><name>StartingIndex</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_Index</relatedStateVariable></argument>
        <argument><name>RequestedCount</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_Count</relatedStateVariable></argument>
        <argument><name>SortCriteria</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_SortCriteria</relatedStateVariable></argument>
        <argument><name>Result</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_Result</relatedStateVariable></argument>
        <argument><name>NumberReturned</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_Count</relatedStateVariable></argument>
        <argument><name>TotalMatches</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_Count</relatedStateVariable></argument>
        <argument><name>UpdateID</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_UpdateID</relatedStateVariable></argument>
      </argumentList>
    </action>
    <action><name>Search</name>
      <argumentList>
        <argument><name>ContainerID</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_ObjectID</relatedStateVariable></argument>
        <argument><name>SearchCriteria</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_SearchCriteria</relatedStateVariable></argument>
        <argument><name>Filter</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_Filter</relatedStateVariable></argument>
        <argument><name>StartingIndex</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_Index</relatedStateVariable></argument>
        <argument><name>RequestedCount</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_Count</relatedStateVariable></argument>
        <argument><name>SortCriteria</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_SortCriteria</relatedStateVariable></argument>
        <argument><name>Result</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_Result</relatedStateVariable></argument>
        <argument><name>NumberReturned</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_Count</relatedStateVariable></argument>
        <argument><name>TotalMatches</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_Count</relatedStateVariable></argument>
        <argument><name>UpdateID</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_UpdateID</relatedStateVariable></argument>
      </argumentList>
    </action>
    <action><name>GetSearchCapabilities</name>
      <argumentList>
        <argument><name>SearchCaps</name><direction>out</direction><relatedStateVariable>SearchCapabilities</relatedStateVariable></argument>
      </argumentList>
    </action>
    <action><name>GetSortCapabilities</name>
      <argumentList>
        <argument><name>SortCaps</name><direction>out</direction><relatedStateVariable>SortCapabilities</relatedStateVariable></argument>
      </argumentList>
    </action>
    <action><name>GetSystemUpdateID</name>
      <argumentList>
        <argument><name>Id</name><direction>out</direction><relatedStateVariable>SystemUpdateID</relatedStateVariable></argument>
      </argumentList>
    </action>
  </actionList>
  <serviceStateTable>
    <stateVariable sendEvents="yes"><name>SystemUpdateID</name><dataType>ui4</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>SearchCapabilities</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>SortCapabilities</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_ObjectID</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_Result</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_BrowseFlag</name><dataType>string</dataType>
      <allowedValueList><allowedValue>BrowseMetadata</allowedValue><allowedValue>BrowseDirectChildren</allowedValue></allowedValueList>
    </stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_Filter</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_SortCriteria</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_Index</name><dataType>ui4</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_Count</name><dataType>ui4</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_SearchCriteria</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_UpdateID</name><dataType>ui4</dataType></stateVariable>
  </serviceStateTable>
</scpd>
"#
}

pub fn cms_scpd() -> &'static str {
    r#"<?xml version="1.0" encoding="utf-8"?>
<scpd xmlns="urn:schemas-upnp-org:service-1-0">
  <specVersion><major>1</major><minor>0</minor></specVersion>
  <actionList>
    <action><name>GetProtocolInfo</name>
      <argumentList>
        <argument><name>Source</name><direction>out</direction><relatedStateVariable>SourceProtocolInfo</relatedStateVariable></argument>
        <argument><name>Sink</name><direction>out</direction><relatedStateVariable>SinkProtocolInfo</relatedStateVariable></argument>
      </argumentList>
    </action>
    <action><name>GetCurrentConnectionIDs</name>
      <argumentList>
        <argument><name>ConnectionIDs</name><direction>out</direction><relatedStateVariable>CurrentConnectionIDs</relatedStateVariable></argument>
      </argumentList>
    </action>
    <action><name>GetCurrentConnectionInfo</name>
      <argumentList>
        <argument><name>ConnectionID</name><direction>in</direction><relatedStateVariable>A_ARG_TYPE_ConnectionID</relatedStateVariable></argument>
        <argument><name>RcsID</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_RcsID</relatedStateVariable></argument>
        <argument><name>AVTransportID</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_AVTransportID</relatedStateVariable></argument>
        <argument><name>ProtocolInfo</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_ProtocolInfo</relatedStateVariable></argument>
        <argument><name>PeerConnectionManager</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_ConnectionManager</relatedStateVariable></argument>
        <argument><name>PeerConnectionID</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_ConnectionID</relatedStateVariable></argument>
        <argument><name>Direction</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_Direction</relatedStateVariable></argument>
        <argument><name>Status</name><direction>out</direction><relatedStateVariable>A_ARG_TYPE_ConnectionStatus</relatedStateVariable></argument>
      </argumentList>
    </action>
  </actionList>
  <serviceStateTable>
    <stateVariable sendEvents="yes"><name>SourceProtocolInfo</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="yes"><name>SinkProtocolInfo</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="yes"><name>CurrentConnectionIDs</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_ConnectionStatus</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_ConnectionManager</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_Direction</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_ProtocolInfo</name><dataType>string</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_ConnectionID</name><dataType>i4</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_AVTransportID</name><dataType>i4</dataType></stateVariable>
    <stateVariable sendEvents="no"><name>A_ARG_TYPE_RcsID</name><dataType>i4</dataType></stateVariable>
  </serviceStateTable>
</scpd>
"#
}

pub fn protocol_info() -> &'static str {
    "http-get:*:audio/mpeg:*,http-get:*:audio/flac:*,http-get:*:audio/mp4:*,http-get:*:audio/wav:*,http-get:*:audio/ogg:*,http-get:*:audio/x-flac:*,http-get:*:audio/x-wav:*,http-get:*:image/jpeg:*"
}

/// DLNA.ORG_FLAGS: streaming, background, connection stalling, DLNA v1.5.
/// OP=01 means Range is supported (byte seek). Samsung and LG look at these flags.
pub fn dlna_flags() -> &'static str {
    "DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000"
}

pub fn duration_hms(ms: Option<i64>) -> String {
    let ms = ms.unwrap_or(0).max(0) as u64;
    let total_s = ms / 1000;
    let h = total_s / 3600;
    let m = (total_s % 3600) / 60;
    let s = total_s % 60;
    let frac = ms % 1000;
    format!("{h}:{m:02}:{s:02}.{frac:03}")
}

pub fn container(id: &str, parent: &str, title: &str, children: usize) -> String {
    format!(
        r#"<container id="{id}" parentID="{parent}" restricted="1" childCount="{children}"><dc:title>{title}</dc:title><upnp:class>object.container.storageFolder</upnp:class></container>"#,
        id = escape(id),
        parent = escape(parent),
        title = escape(title),
    )
}

pub fn item(track: &TrackRow, parent: &str, base: &str, mime: &str) -> String {
    let title = track
        .title
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Track {}", track.id));
    let artist = track.artist.clone().unwrap_or_default();
    let album = track.album.clone().unwrap_or_default();
    let genre = track.genre.clone().unwrap_or_default();
    let track_no = track.track_no.unwrap_or(0);
    let duration = duration_hms(track.duration_ms);
    let art = format!("{base}/media/art/{}", track.id);
    let res = format!("{base}/media/track/{}", track.id);
    let proto = format!("http-get:*:{mime}:{}", dlna_flags());
    format!(
        r#"<item id="track:{id}" parentID="{parent}" restricted="1"><dc:title>{title}</dc:title><dc:creator>{artist}</dc:creator><upnp:artist>{artist}</upnp:artist><upnp:album>{album}</upnp:album><upnp:genre>{genre}</upnp:genre><upnp:originalTrackNumber>{track_no}</upnp:originalTrackNumber><upnp:albumArtURI dlna:profileID="JPEG_TN">{art}</upnp:albumArtURI><upnp:class>object.item.audioItem.musicTrack</upnp:class><res protocolInfo="{proto}" duration="{duration}" size="{size}">{res}</res></item>"#,
        id = track.id,
        parent = escape(parent),
        title = escape(&title),
        artist = escape(&artist),
        album = escape(&album),
        genre = escape(&genre),
        art = escape(&art),
        proto = escape(&proto),
        size = track.size.max(0),
        res = escape(&res),
    )
}

pub fn didl(inner: &str) -> String {
    format!(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:dlna="urn:schemas-dlna-org:metadata-1-0/">{inner}</DIDL-Lite>"#
    )
}

pub fn soap_response(service: &str, action: &str, inner: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:{action}Response xmlns:u="urn:schemas-upnp-org:service:{service}:1">
      {inner}
    </u:{action}Response>
  </s:Body>
</s:Envelope>
"#
    )
}

pub fn soap_fault(msg: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>{}</faultstring></s:Fault></s:Body></s:Envelope>"#,
        escape(msg)
    )
}

/// Pull a SOAP argument by local name. Enough for Browse / Search / GetProtocolInfo.
/// Uses quick-xml so namespaced tags (`u:ObjectID`) still match.
pub fn soap_arg(body: &str, name: &str) -> Option<String> {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let mut reader = Reader::from_str(body);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut capture = false;
    let mut text = String::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = e.local_name();
                if local.as_ref() == name.as_bytes() {
                    capture = true;
                    text.clear();
                }
            }
            Ok(Event::Empty(e)) => {
                if e.local_name().as_ref() == name.as_bytes() {
                    return Some(String::new());
                }
            }
            Ok(Event::Text(t)) if capture => {
                if let Ok(s) = t.xml_content() {
                    text.push_str(&s);
                }
            }
            Ok(Event::End(e)) if capture && e.local_name().as_ref() == name.as_bytes() => {
                return Some(text);
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    None
}

pub fn soap_action(headers_action: Option<&str>, body: &str) -> String {
    if let Some(a) = headers_action {
        let a = a.trim().trim_matches('"');
        if let Some((_, act)) = a.rsplit_once('#') {
            return act.to_string();
        }
    }
    for name in [
        "Browse",
        "Search",
        "GetSearchCapabilities",
        "GetSortCapabilities",
        "GetSystemUpdateID",
        "GetProtocolInfo",
        "GetCurrentConnectionIDs",
        "GetCurrentConnectionInfo",
    ] {
        if body.contains(name) {
            return name.into();
        }
    }
    String::new()
}

pub fn object_id_encode(kind: &str, value: &str) -> String {
    format!("{kind}:{}", percent_encode(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TrackRow;

    fn sample() -> TrackRow {
        TrackRow {
            id: 7,
            path: "/music/a.mp3".into(),
            title: Some("Song & Dance".into()),
            artist: Some("A".into()),
            album_artist: Some("A".into()),
            album: Some("LP".into()),
            genre: Some("Rock".into()),
            composer: None,
            comment: None,
            grouping: None,
            year: Some(1999),
            track_no: Some(2),
            disc_no: Some(1),
            bpm: None,
            duration_ms: Some(125000),
            bitrate: Some(320),
            sample_rate: Some(44100),
            bit_depth: None,
            channels: Some(2),
            codec: Some("mp3".into()),
            size: 1000,
            mtime: 0,
            has_art: true,
            rating: Some(80),
            favorite: false,
            play_count: 0,
            skip_count: 0,
            last_played: None,
            custom1: None,
            custom2: None,
            custom3: None,
            custom4: None,
            date_added: Some(1),
            position: None,
            source: "local".into(),
            hidden: false,
            suno_id: None,
            downloaded: false,
        }
    }

    #[test]
    fn device_and_didl_escape_and_include_dlna_flags() {
        let d = device_description("Living Room", "abc");
        assert!(d.contains("MediaServer:1"));
        assert!(d.contains("Living Room"));
        let item = item(&sample(), "all", "http://192.168.0.2:8200", "audio/mpeg");
        assert!(item.contains("Song &amp; Dance"));
        assert!(item.contains("DLNA.ORG_OP=01"));
        assert!(item.contains("0:02:05.000"));
        assert!(item.contains("/media/art/7"));
        let didl = didl(&item);
        assert!(didl.contains("DIDL-Lite"));
        let soap = soap_response("ContentDirectory", "Browse", "<Result>x</Result>");
        assert!(soap.contains("BrowseResponse"));
        assert_eq!(
            soap_arg("<ObjectID>all</ObjectID>", "ObjectID").as_deref(),
            Some("all")
        );
        assert_eq!(
            soap_action(
                Some("\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\""),
                ""
            ),
            "Browse"
        );
    }
}
