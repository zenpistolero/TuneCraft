import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./AgentPanel.css";
import { HelpTip } from "./HelpTip";

interface ApiInfo {
  enabled: boolean;
  port: number;
  running: boolean;
  error: string | null;
  connectionFile: string;
}

/** The "Agent control" settings: turns the local API on or off. See docs/AGENT_CONTROL.md. */
export function AgentPanel({ onClose }: { onClose: () => void }) {
  const [info, setInfo] = useState<ApiInfo | null>(null);
  const [port, setPort] = useState("");
  const [error, setError] = useState<string | null>(null);

  const apply = (p: Promise<ApiInfo>) =>
    p
      .then((i) => {
        setInfo(i);
        setPort(String(i.port));
        setError(null);
      })
      .catch((e) => setError(String(e)));

  useEffect(() => {
    apply(invoke<ApiInfo>("api_info"));
  }, []);

  const set = (enabled: boolean) =>
    apply(invoke<ApiInfo>("api_set", { enabled, port: Number(port) || null }));

  return (
    <div className="agent-backdrop" onClick={onClose}>
      <div className="agent-panel" onClick={(e) => e.stopPropagation()}>
        <h3>Agent control <HelpTip id="agent" /></h3>
        <p>
          Lets scripts, the <code>tunecraft</code> command-line tool and AI agents (through MCP) control this player. It only
          listens on this computer and every request needs a secret token. Off by default.
        </p>
        {info && (
          <>
            <label className="agent-row">
              <input type="checkbox" checked={info.enabled} onChange={(e) => set(e.target.checked)} />
              Allow local control
              <HelpTip id="allowLocal" />
              <span className={info.running ? "agent-on" : "agent-off"}>{info.running ? "● running" : "○ off"}</span>
            </label>
            <label className="agent-row">
              Port
              <input value={port} onChange={(e) => setPort(e.target.value)} size={6} />
              <button onClick={() => set(info.enabled)}>Apply</button>
            </label>
            <div className="agent-row">
              <button onClick={() => apply(invoke<ApiInfo>("api_reset_token"))}>New token</button>
              <span>Makes the old token stop working.</span>
            </div>
            <p className="agent-file">
              Port and token are saved in <code>{info.connectionFile}</code> (readable only by you); the command-line tool reads them from
              there.
            </p>
            {info.error && <p className="error">{info.error}</p>}
          </>
        )}
        {error && <p className="error">{error}</p>}
        <div className="agent-row">
          <button onClick={onClose}>Close</button>
        </div>
      </div>
    </div>
  );
}
