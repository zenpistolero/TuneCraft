import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import "./App.css";

interface AudioDevice {
  name: string;
  isDefault: boolean;
}

function App() {
  const [version, setVersion] = useState("...");
  const [devices, setDevices] = useState<AudioDevice[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    getVersion().then(setVersion).catch((e) => setError(String(e)));
    invoke<AudioDevice[]>("audio_devices")
      .then(setDevices)
      .catch((e) => setError(String(e)));
  }, []);

  return (
    <main className="container">
      <h1>Hello, TuneCraft</h1>
      <p className="version">Version {version} (pre-alpha)</p>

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
