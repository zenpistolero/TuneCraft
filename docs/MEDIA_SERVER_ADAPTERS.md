# Media server adapters

TuneCraft can serve its library on the home LAN. The feature is **off by default**. Two adapters ship today:

| Adapter | Protocol | Typical clients |
|---|---|---|
| `dlna` | DLNA / UPnP AV MediaServer (SSDP + ContentDirectory + ConnectionManager) | Samsung / LG / Sony TVs, VLC, BubbleUPnP, Kodi |
| `subsonic` | OpenSubsonic / Subsonic REST 1.16.1 at `/rest/*` | Symfonium, DSub, play:Sub, Feishin, Supersonic |

Both share one library view and one stream service (`src-tauri/src/media_server/stream.rs`). Local files are served with HTTP Range. Suno cloud tracks are proxied through the existing Suno stream cache; clients never see Suno URLs or tokens. A downloaded local copy is used when it exists.

## Adding an adapter

1. Create `src-tauri/src/media_server/<name>/mod.rs`.
2. Implement [`MediaServerAdapter`](../src-tauri/src/media_server/adapter.rs): `id`, `name`, `port`, `capabilities`, `start`, `stop`, `status`.
3. Handle your HTTP paths in a `handle(...)` function and call it from `media_server::route`.
4. Register the adapter in `Manager::start` and add a Settings toggle plus `/v1/media-server/config` field.
5. Keep the adapter read-only. The only writes allowed on the media server are Subsonic `star` / `unstar` / `setRating` / `scrobble`, and those update TuneCraft user data only.
6. Add unit tests that do not touch real network devices. Reuse `testhttp` for mock HTTP servers.

Do **not** mount the localhost `/v1` agent API on the media-server port. Do **not** add GPL or LGPL UPnP crates; SSDP and the MediaServer SOAP/XML are implemented on `std` / `socket2` / `quick-xml`.

## Security notes

- Off by default. LAN-only by default: non-private source IPs are rejected unless **Allow outside my network** is on (warning, off by default).
- Hidden tracks are omitted unless **Include hidden tracks** is on.
- Subsonic passwords live in `media-server-users.json` in the app data folder (mode 0600 on Unix), the same pattern as `suno-credentials.json`. Token+salt authentication needs the original password, so it is not hashed away. Passwords are never logged and never returned by status APIs.
- The media server never serves `/v1` and never returns Suno credentials.
