import { useState } from "react";
import type { Rule, SmartRules } from "./types";
import { HelpTip } from "./HelpTip";

type Kind = "text" | "num" | "bool" | "date";
const FIELDS: { key: string; label: string; kind: Kind }[] = [
  { key: "title", label: "Title", kind: "text" },
  { key: "artist", label: "Artist", kind: "text" },
  { key: "album_artist", label: "Album Artist", kind: "text" },
  { key: "album", label: "Album", kind: "text" },
  { key: "genre", label: "Genre", kind: "text" },
  { key: "composer", label: "Composer", kind: "text" },
  { key: "grouping", label: "Grouping", kind: "text" },
  { key: "comment", label: "Comment", kind: "text" },
  { key: "codec", label: "Kind", kind: "text" },
  { key: "path", label: "Location", kind: "text" },
  { key: "custom1", label: "Custom 1", kind: "text" },
  { key: "custom2", label: "Custom 2", kind: "text" },
  { key: "custom3", label: "Custom 3", kind: "text" },
  { key: "custom4", label: "Custom 4", kind: "text" },
  { key: "year", label: "Year", kind: "num" },
  { key: "bpm", label: "BPM", kind: "num" },
  { key: "duration", label: "Time (seconds)", kind: "num" },
  { key: "rating", label: "Rating (0-100, 20 per star)", kind: "num" },
  { key: "play_count", label: "Plays", kind: "num" },
  { key: "skip_count", label: "Skips", kind: "num" },
  { key: "bitrate", label: "Bitrate", kind: "num" },
  { key: "sample_rate", label: "Sample Rate", kind: "num" },
  { key: "bit_depth", label: "Bit Depth", kind: "num" },
  { key: "channels", label: "Channels", kind: "num" },
  { key: "favorite", label: "Favorite", kind: "bool" },
  { key: "last_played", label: "Last Played", kind: "date" },
  { key: "date_added", label: "Date Added", kind: "date" },
  { key: "mtime", label: "Modified", kind: "date" },
];
const OPS: Record<Kind, [string, string][]> = {
  text: [
    ["contains", "contains"],
    ["not_contains", "does not contain"],
    ["is", "is"],
    ["is_not", "is not"],
    ["starts_with", "starts with"],
    ["ends_with", "ends with"],
    ["is_empty", "is empty"],
    ["not_empty", "is not empty"],
  ],
  num: [
    ["ge", "≥"],
    ["gt", ">"],
    ["le", "≤"],
    ["lt", "<"],
    ["eq", "="],
    ["ne", "≠"],
    ["is_empty", "is not set"],
    ["not_empty", "is set"],
  ],
  bool: [["is", "is"]],
  date: [
    ["in_last_days", "in the last (days)"],
    ["not_in_last_days", "not in the last (days)"],
    ["before", "before"],
    ["after", "after"],
    ["is_empty", "never"],
    ["not_empty", "has a date"],
  ],
};
const SORT_FIELDS = ["title", "artist", "album", "year", "rating", "play_count", "last_played", "date_added", "bpm", "duration"];

const kindOf = (field: string): Kind => FIELDS.find((f) => f.key === field)?.kind ?? "text";
const noValue = (op: string) => op === "is_empty" || op === "not_empty";
const defaultValue = (kind: Kind, op: string): unknown =>
  kind === "bool" ? true : kind === "num" ? 0 : kind === "date" ? (op === "before" || op === "after" ? Date.now() : 30) : "";

function ValueInput({ rule, onChange }: { rule: Rule; onChange: (v: unknown) => void }) {
  const kind = kindOf(rule.field);
  if (noValue(rule.op)) return null;
  if (kind === "bool") {
    return (
      <select value={rule.value === false ? "no" : "yes"} onChange={(e) => onChange(e.target.value === "yes")}>
        <option value="yes">yes</option>
        <option value="no">no</option>
      </select>
    );
  }
  if (kind === "date" && (rule.op === "before" || rule.op === "after")) {
    const ms = Number(rule.value);
    return (
      <input
        type="date"
        value={Number.isFinite(ms) ? new Date(ms).toISOString().slice(0, 10) : ""}
        onChange={(e) => e.target.value && onChange(Date.parse(e.target.value))}
      />
    );
  }
  if (kind === "num" || kind === "date") {
    return <input type="number" value={String(rule.value ?? "")} onChange={(e) => onChange(e.target.value === "" ? 0 : Number(e.target.value))} />;
  }
  return <input type="text" value={String(rule.value ?? "")} onChange={(e) => onChange(e.target.value)} />;
}

export function SmartEditor({ initial, onSave, onCancel }: { initial: SmartRules; onSave: (r: SmartRules) => void; onCancel: () => void }) {
  const [r, setR] = useState<SmartRules>(initial);
  const setRule = (i: number, patch: Partial<Rule>) => setR({ ...r, rules: r.rules.map((x, j) => (j === i ? { ...x, ...patch } : x)) });
  const sort = r.sorts[0];

  return (
    <div className="smart">
      <div>
        <HelpTip id="newSmart" />
        Match{" "}
        <select value={r.matchAny ? "any" : "all"} onChange={(e) => setR({ ...r, matchAny: e.target.value === "any" })}>
          <option value="all">all</option>
          <option value="any">any</option>
        </select>{" "}
        of these rules:
      </div>
      {r.rules.map((rule, i) => {
        const kind = kindOf(rule.field);
        return (
          <div className="rule" key={i}>
            <select
              value={rule.field}
              onChange={(e) => {
                const k = kindOf(e.target.value);
                const op = OPS[k][0][0];
                setRule(i, { field: e.target.value, op, value: defaultValue(k, op) });
              }}
            >
              {FIELDS.map((f) => (
                <option key={f.key} value={f.key}>
                  {f.label}
                </option>
              ))}
            </select>
            <select value={rule.op} onChange={(e) => setRule(i, { op: e.target.value, value: defaultValue(kind, e.target.value) })}>
              {OPS[kind].map(([k, label]) => (
                <option key={k} value={k}>
                  {label}
                </option>
              ))}
            </select>
            <ValueInput rule={rule} onChange={(value) => setRule(i, { value })} />
            <button onClick={() => setR({ ...r, rules: r.rules.filter((_, j) => j !== i) })} title="Remove this rule. Does not change music files.">
              ✕
            </button>
          </div>
        );
      })}
      <div>
        <button onClick={() => setR({ ...r, rules: [...r.rules, { field: "genre", op: "contains", value: "" }] })}>+ Add rule</button>
      </div>
      <div className="rule">
        Sort by{" "}
        <select
          value={sort?.key ?? ""}
          onChange={(e) => setR({ ...r, sorts: e.target.value ? [{ key: e.target.value, desc: sort?.desc ?? false }] : [] })}
        >
          <option value="">artist, album (default)</option>
          {SORT_FIELDS.map((k) => (
            <option key={k} value={k}>
              {k.replace("_", " ")}
            </option>
          ))}
        </select>
        <select
          value={sort?.desc ? "desc" : "asc"}
          disabled={!sort}
          onChange={(e) => sort && setR({ ...r, sorts: [{ key: sort.key, desc: e.target.value === "desc" }] })}
        >
          <option value="asc">ascending</option>
          <option value="desc">descending</option>
        </select>
        Limit to{" "}
        <input
          type="number"
          min={1}
          placeholder="no limit"
          value={r.limit ?? ""}
          onChange={(e) => setR({ ...r, limit: e.target.value === "" ? null : Math.max(1, Number(e.target.value)) })}
        />{" "}
        songs
      </div>
      <div>
        <button onClick={() => onSave(r)}>Save rules</button> <button onClick={onCancel}>Cancel</button>
      </div>
    </div>
  );
}
