# Bloodhound

A personal desktop news reader that shows how different parts of the world cover the same event. Stage 1 of `docs/build-brief.md` is built: fetching, Wire copy collapsing, grouping into Stories and the home list.

- `GLOSSARY.md`: the vocabulary. Use these words, spelled this way, in code, in the interface and when talking to the owner.
- `docs/adr/`: decisions that look wrong without their reasons. Read before changing how Perspective is assigned, adding a server, or showing Article text.
- `docs/build-brief.md`: what to build, in which order, and what counts as done for each stage. Read before starting any stage.
- `sources.toml`: the Source list. Every Perspective judgment lives here and is the owner's; never edit a Bloc, Lean, State-affiliated flag or Stance without being asked.

## Layout

- `src-tauri/src/`: the Rust core. `feed` fetches, `wire` collapses Wire copy, `embed` and `grouping` form Stories, `ranking` and `home` build the home list, `pipeline` ties them together, `store` is the SQLite file.
- `src/`: the React and TypeScript interface. It only draws what `home.rs` serves.

## Commands

- `pnpm install`, then `pnpm fetch-model` once after cloning: the grouping model is too large for git.
- `pnpm tauri dev`: run the app.
- `pnpm test`: the Rust tests. Grouping, Wire copy collapsing and ranking are tested there.
- `cargo run --release --example grouping_report -- <scratch.sqlite> --fetch` (from `src-tauri/`): print how real Articles group, for tuning `grouping::Rules`. Change those numbers only against this report.
