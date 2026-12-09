import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import "./App.css";

interface AudioDevice {
  name: string;
  isDefault: boolean;
}

interface PlayerStatus {
  state: "stopped" | "playing" | "paused";
  index: number | null;
  path: string | null;
  positionSecs: number;
  durationSecs: number | null;
  volume: number;
  queueLen: number;
  underrunFrames: number;
  error: string | null;
}

const fmt = (s: number) => Math.floor(s / 60) + ":" + String(Math.floor(s % 60)).padStart(2, "0");

function App() {
  const [version, setVersion] = useState("...");
  const [devices, setDevices] = useState<AudioDevice[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [files, setFiles] = useState("");
  const [status, setStatus] = useState<PlayerStatus | null>(null);

  useEffect(() => {
    getVersion().then(setVersion).catch((e) => setError(String(e)));
    invoke<AudioDevice[]>("audio_devices")
      .then(setDevices)
      .catch((e) => setError(String(e)));
    const poll = () => invoke<PlayerStatus>("status").then(setStatus).catch(() => {});
    poll();
    const id = setInterval(poll, 500);
    return () => clearInterval(id);
  }, []);

  // Runs a player command and shows any error it returns.
  const run = (cmd: string, args?: Record<string, unknown>) =>
    invoke(cmd, args).then(() => setError(null)).catch((e) => setError(String(e)));

  const playFiles = () => {
    const paths = files.split("\n").map((p) => p.trim()).filter(Boolean);
    if (paths.length > 0) run("play_files", { paths });
  };

  return (
    <main className="container">
      <h1>Hello, TuneCraft</h1>
      <p className="version">Version {version} (pre-alpha)</p>

      <section>
        <h2>Player (gapless test)</h2>
        <textarea
          rows={4}
          placeholder="One audio file path per line"
          value={files}
          onChange={(e) => setFiles(e.target.value)}
        />
        <div className="row">
          <button onClick={playFiles}>Play</button>
          <button onClick={() => run("pause")}>Pause</button>
          <button onClick={() => run("resume")}>Resume</button>
          <button onClick={() => run("next")}>Next</button>
          <button onClick={() => run("stop")}>Stop</button>
        </div>
        {status && (
          <>
            <p>
              {status.state}
              {status.path && " · track " + ((status.index ?? 0) + 1) + " of " + status.queueLen + " · " + status.path}
            </p>
            {status.durationSecs !== null && (
              <label className="row">
                {fmt(status.positionSecs)}
                <input
                  type="range"
                  min={0}
                  max={status.durationSecs}
                  step={1}
                  value={Math.min(status.positionSecs, status.durationSecs)}
                  onChange={(e) => run("seek", { secs: Number(e.target.value) })}
                />
                {fmt(status.durationSecs)}
              </label>
            )}
            <label className="row">
              Volume
              <input
                type="range"
                min={0}
                max={1}
                step={0.05}
                defaultValue={status.volume}
                onChange={(e) => run("set_volume", { volume: Number(e.target.value) })}
              />
            </label>
            {status.error && <p className="error">{status.error}</p>}
          </>
        )}
      </section>

      <section>
        <h2>Audio output devices</h2>
        {error && <p className="error">{error}</p>}
        {devices === null && !error && <p>Looking for devices...</p>}
        {devices !== null && devices.length === 0 && <p>No output devices found.</p>}
        {devices !== null && devices.length > 0 && (
          <ul>
            {devices.map((d) => (
              <li key={d.name}>
                {d.name}
                {d.isDefault && <span className="badge">default</span>}
              </li>
            ))}
          </ul>
        )}
      </section>
    </main>
  );
}

export default App;
