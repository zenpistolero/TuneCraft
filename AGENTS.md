# AGENTS.md — TuneCraft

Guidance for AI coding agents working in this repository. The nearest AGENTS.md wins. Human-readable overview: [README.md](README.md); architecture: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md); layout, migrations, and extension points: [CLAUDE.md](CLAUDE.md).

## Project

TuneCraft is an MIT-licensed, cross-platform (Windows, macOS, Linux) music player and library manager with a familiar iTunes-style UI. Stack: Tauri 2 + Rust core (cpal output, symphonia decode, lofty tags, rusqlite/SQLite) with a React + TypeScript (Vite) UI. Status: pre-alpha. Scope and phases: [ROADMAP.md](ROADMAP.md). Research: [docs/research/](docs/research/).

## Interaction style

- Be direct, honest and concise. No fluff.
- Expand every acronym the first time it is used (example: ALSA (Advanced Linux Sound Architecture)).
- The maintainer builds small personal tools and is not a professional software engineer. Explain only when needed or when the decision is high-impact.
- When you need input, ask **numbered questions**; the maintainer replies by number.
- For trivial or fully specified work, just do it. For large, risky or ambiguous work, surface the key decisions first.

## Hard rules

1. **Never write to user music files without the safety flow:** build a plan → show a preview/diff → require confirmation → back up or journal → provide undo. Any feature that mutates files needs a dry-run mode and tests proving the undo works.
2. **Tests and examples must never touch real user libraries.** Use small generated fixtures in a temp directory.
3. **No GPL/LGPL/proprietary code, assets or text.** Do not copy or port from Strawberry, Clementine, Tauon, Dopamine, Lollypop, Rhythmbox, Quod Libet, Navidrome, Feishin, Jellyfin, Winamp, etc. Implement behavior from public docs and user-visible behavior. Permissive projects (for example Museeks, MIT) may be studied with attribution. Dependencies must be MIT, Apache-2.0, BSD or similarly permissive (MPL-2.0 such as symphonia is allowed); check before adding one.
4. **Playback stays in Rust.** Do not use HTML `<audio>` or Web Audio for the engine (gapless and cross-OS behavior are unreliable in webviews).
5. **Do not run `git init`.** The maintainer has approved pushing TuneCraft to origin main after each successful milestone, so there is no need to ask (solo project). Push after each successful milestone. Main branch only; no branches or forks. After each successful milestone, make a commit with a plain, descriptive message. Avoid docs-only commits unless substantial.
6. Do not add secrets, tokens or personal paths to the repo.
7. **Never output audio to the HDMI device** (the monitor) in tests or examples. Choose a non-HDMI output device explicitly.

## Verification loop

1. Edit → 2. Lint → 3. Build → 4. Test/run. Lint is not "done"; a real build and test are.

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm run build
cargo deny check licenses
python3 scripts/check_npm_licenses.py
```


For app-level checks: `npm run tauri build -- --debug --no-bundle`. Report results clearly (success, failures, warnings). Agents cannot hear audio or see GUI on every OS; prefer tests that render audio to a file or buffer and check it objectively, and ask the maintainer to try real devices.

## Style

- Prefer minimal, clean diffs and simple, readable, idiomatic code.
- Stub modules carry doc comments that say what they will own; keep them accurate when you fill them in.
- Staged "plan then apply" design, thorough READMEs, and MIT license are the house style.
