# Contributing to TuneCraft

Thanks for helping! TuneCraft is pre-alpha, so the best contributions right now are bug reports, ideas and small focused fixes.

1. **Open an issue first** for anything bigger than a typo, so we can agree on the approach.
2. **Keep changes small** and focused. One idea per change.
3. **Run the checks** before you submit (see "Checks" in [README.md](README.md)): `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run build`, `cargo deny check licenses`, and `python3 scripts/check_npm_licenses.py`.
4. **License rule:** do not copy code, icons or text from GPL/LGPL/proprietary players. Features and behavior are fair game; source code is not. Write it fresh.
5. **Preview-before-write:** any code that modifies a user's files must support plan → dry run → backup → undo. See [AGENTS.md](AGENTS.md).
6. Use plain, descriptive commit messages (for example: "Add gapless queue to audio engine").

By contributing you agree your work is released under the [MIT License](LICENSE).
