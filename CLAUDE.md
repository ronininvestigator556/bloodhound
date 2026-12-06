# Bloodhound

A personal desktop news reader that shows how different parts of the world cover the same event. Stages 1 and 2 of `docs/build-brief.md` are built: fetching, Wire copy collapsing, grouping into Stories, filing into Beats, Blindspots, search, the saved list, read state and the Sources screen. Stage 3, Briefings, is built: the local writer and the paid writer both work, and the Settings screen chooses between them. News by place is built too, Local included: the owner types where they are and sees the Articles of the local Sources that cover it.

- `GLOSSARY.md`: the vocabulary. Use these words, spelled this way, in code, in the interface and when talking to the owner.
- `docs/adr/`: decisions that look wrong without their reasons. Read before changing how Perspective is assigned, adding a server, or showing Article text.
- `docs/build-brief.md`: what to build, in which order, and what counts as done for each stage. Read before starting any stage.
- `sources.toml`: the Source list. Every Perspective judgment lives here and is the owner's; never edit a Bloc, Lean, State-affiliated flag or Stance without being asked.
- `beats.toml`: example headlines for each Beat, and for news that fits no Beat. A Story is filed by how like these its Articles are. Correct a misfiling by adding an example, not by changing code.
- `local.toml`: the local Source list, for Local news: outlets that cover one part of the United States, each with the town it is centred on and how far it reaches. Alabama only so far. A local Source has no Perspective; never give one a Bloc or a Lean.
- `places.toml`: the place names that put a Story at a Desk (World, US, Europe and so on). Correct a Story at the wrong Desk by adding or removing a name, not by changing code. "Desk" is a working word; the owner has not chosen the term.

## Layout

- `src-tauri/src/`: the Rust core. `feed` fetches, `wire` collapses Wire copy, `embed` and `grouping` form Stories, `beats` files them under Beats, `desks` says where each happens, `gazetteer` knows the towns, cities and counties of the United States (bundled in `src-tauri/data/us-places.tsv`), `local` shows the local Sources' Articles for the place the owner typed, `ranking` and `home` build what the interface shows (the home list, search results, the Source list), `pipeline` ties them together, `store` is the SQLite file. `briefing` writes Briefings through a `Writer` (`briefing/ollama.rs` is the local one, `briefing/anthropic.rs` the paid one) and `reader` fetches the Article text the writer reads. `settings` is what the owner has chosen, kept in the database; `secrets` keeps the paid writer's API key in the operating system's keychain and nowhere else.
- `src/`: the React and TypeScript interface. It only draws what `home.rs` serves. `App.tsx` is the sidebar and what is on screen, `Stories.tsx` the Story list, `Briefing.tsx` the Briefing in an opened Story, `Sources.tsx` the Sources screen, `Local.tsx` the Local screen, `Settings.tsx` the Settings screen.

## Commands

- `pnpm install`, then `pnpm fetch-model` once after cloning: the grouping model is too large for git.
- `pnpm tauri dev`: run the app.
- `pnpm test`: the Rust tests. Grouping, Wire copy collapsing, Beat filing, ranking and the views are tested there.
- `cargo run --release --example grouping_report -- <scratch.sqlite> --fetch` (from `src-tauri/`): print how real Articles group, for tuning `grouping::Rules`. Change those numbers only against this report.
- `cargo run --release --example beats_report -- <scratch.sqlite>` (from `src-tauri/`): print which Stories land in which Beat and which are hidden, for tuning `beats::FilingRules` and `beats.toml`. Run it on a database the grouping report has filled.
- `cargo run --release --example desks_report -- <scratch.sqlite>` (from `src-tauri/`): print which open Stories sit at which Desk and which at none, for tuning `places.toml`.

- `cargo run --release --example local_report -- <scratch.sqlite> "Birmingham, AL" --fetch` (from `src-tauri/`): fetch the local Sources that cover a place and print what the Local screen would show, for tuning `local.toml`.
- `python3 scripts/make-us-places.py <folder>`: remake the bundled list of US places from the Census Bureau's files. Needed only when the Bureau publishes new ones.

## Briefings

- Writing one needs Ollama running with `qwen2.5:7b` (`ollama pull qwen2.5:7b`), unless another model or the paid writer is chosen in Settings. `gemma4:12b` writes better Briefings but holds about 9 GB of the owner's 16 GB while it does; the owner chose to keep `qwen2.5:7b` as the default, so do not change it without the owner saying so. `BLOODHOUND_BRIEFING_MODEL=<name> pnpm tauri dev` tries another model Ollama has, whatever Settings says.
- The paid writer's API key is typed into Settings by the owner. Never read it, print it or put it anywhere but the keychain (`secrets.rs`).
- The instructions the writer is given are the `.txt` files in `src-tauri/src/briefing/`. Change them only against real Briefings: write several before and after, and read them.
- Everything a writer returns is checked in `briefing/mod.rs`. A statement that cites no Article that was read is dropped; never loosen that to make a Briefing look fuller.
