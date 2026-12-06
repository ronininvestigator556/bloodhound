# Bloodhound

A personal desktop news reader that shows how different parts of the world cover the same event. Stages 1 and 2 of `docs/build-brief.md` are built: fetching, Wire copy collapsing, grouping into Stories, filing into Beats, Blindspots, search, the saved list, read state and the Sources screen.

- `GLOSSARY.md`: the vocabulary. Use these words, spelled this way, in code, in the interface and when talking to the owner.
- `docs/adr/`: decisions that look wrong without their reasons. Read before changing how Perspective is assigned, adding a server, or showing Article text.
- `docs/build-brief.md`: what to build, in which order, and what counts as done for each stage. Read before starting any stage.
- `sources.toml`: the Source list. Every Perspective judgment lives here and is the owner's; never edit a Bloc, Lean, State-affiliated flag or Stance without being asked.
- `beats.toml`: example headlines for each Beat, and for news that fits no Beat. A Story is filed by how like these its Articles are. Correct a misfiling by adding an example, not by changing code.

## Layout

- `src-tauri/src/`: the Rust core. `feed` fetches, `wire` collapses Wire copy, `embed` and `grouping` form Stories, `beats` files them under Beats, `ranking` and `home` build what the interface shows (the home list, search results, the Source list), `pipeline` ties them together, `store` is the SQLite file.
- `src/`: the React and TypeScript interface. It only draws what `home.rs` serves. `App.tsx` is the sidebar and what is on screen, `Stories.tsx` the Story list, `Sources.tsx` the Sources screen.

## Commands

- `pnpm install`, then `pnpm fetch-model` once after cloning: the grouping model is too large for git.
- `pnpm tauri dev`: run the app.
- `pnpm test`: the Rust tests. Grouping, Wire copy collapsing, Beat filing, ranking and the views are tested there.
- `cargo run --release --example grouping_report -- <scratch.sqlite> --fetch` (from `src-tauri/`): print how real Articles group, for tuning `grouping::Rules`. Change those numbers only against this report.
- `cargo run --release --example beats_report -- <scratch.sqlite>` (from `src-tauri/`): print which Stories land in which Beat and which are hidden, for tuning `beats::FilingRules` and `beats.toml`. Run it on a database the grouping report has filled.
