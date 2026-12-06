# Build brief

What to build and in what order, as agreed with the owner on 2026-12-04. Vocabulary is in `GLOSSARY.md`; the reasons behind the three load-bearing choices are in `docs/adr/`. This file holds everything else that was decided and is not yet visible in code. Delete a section once the code makes it obvious.

## Stack

- **Tauri 2**: Rust core, web interface drawn by the system web view. One codebase for macOS, Windows and Linux.
- **Interface**: React and TypeScript.
- **Storage**: one SQLite file in the app's data folder.
- **Source list**: a plain text file in the repo (format is yours to choose), holding each Source's feeds, country, funder and Perspective.
- **Grouping model**: a small embedding model that ships inside the app, so Stories form with nothing else running.
- **Briefing writer**: behind one interface with two implementations, a local Ollama model (the default) and a paid API chosen in settings.
- **License**: MIT. The GitHub repo stays private until the app is usable.

Verify on macOS only. Keep the code portable; Windows and Linux builds come later and stay unverified until someone runs them.

## Stages

Each stage ends in an app the owner can open and use. Finish one before starting the next.

### Stage 1: Stories from real news

About 20 Sources spanning as many Blocs as possible, fetched, grouped into Stories, and shown in the home list with a coverage bar by Bloc.

This stage exists to test the riskiest assumption: that automatic grouping works on real news. Done when the owner has looked at a day of real Stories and judged the grouping good enough to build on. If it is not, fix grouping before Stage 2.

### Stage 2: The full reader

The full Source list (100 to 150 Sources across the nine Beats), filing into Beats, Blindspots and Silent Blocs, search over headlines, a saved list, and read and unread state.

Done when every Beat shows Stories, every Source in the list fetches or is reported as failing, and the owner has reviewed the Source list's Perspectives.

### Stage 3: Briefings

Written when a Story is opened, never ahead of time. Done when a Briefing meets every rule under "Briefing rules" below and the owner has read several and said whether the local model is good enough.

The owner asked on 2026-12-06 for Briefings with the local model to be prioritized. Start this stage as soon as Stage 2's code is in; do not wait for the owner's review of the Source list.

Built so far (2026-12-06): the local writer, `qwen2.5:7b` unless another model is chosen in Settings. `gemma4:12b` wrote fuller and better-cited Briefings than `qwen2.5:7b` and `qwen3.5:9b` on the same three Stories in about the same two to five minutes, but holds about 9 GB of memory while it writes and for ten minutes after, which on the owner's 16 GB Mac left 9% of memory free and 14 GB in swap (72% is free with no model loaded). The owner chose to keep `qwen2.5:7b` as the default (2026-12-06); `gemma4:12b` stays one choice away in Settings. A Briefing is written in small jobs because the local model is small: each of up to twelve Articles, spread over the Blocs, is read on its own; the overview is written from the notes; disputes are found among the claims.

Also built (2026-12-06, overnight, with the owner's leave to use judgment): the paid writer and the Settings screen. The paid writer is a Claude model over Anthropic's API, chosen in Settings and never the default. Its API key is typed in Settings by the owner and kept in the operating system's keychain. It does the same small jobs as the local writer, reading four Articles at a time. The owner entered a key on 2026-12-06 and it wrote its first real Briefing that day (Claude Opus 5.5, nine overview statements, three disputes, three figures from twelve Articles); the owner has still to read several and say whether it counts as done. Both choices, Anthropic and the keychain, are the owner's to overrule.

Not built yet:

- **What each Bloc leaves out.** Tried and left out. Asked which Articles carry a given statement, the local model said "not there" for facts that were in the text, about one time in three. A wrong "leaves out" is worse than none, so the Briefing shows what each Bloc's Sources report and stops there. Try again with the paid writer.

### Later: news by place

Asked for by the owner on 2026-12-06. Stories sorted by where they happen, alongside Beats: World, US, Europe, Russia, Asia, Middle East, Eastern Europe, and Local. Local is news for where the user is, found automatically or typed in by the user (they may be on a VPN).

Built (2026-12-06, overnight, with the owner's leave to use judgment): every place but Local. Each is listed in the sidebar under the Beats. A Story gets its place from the names in its Articles' headlines (`places.toml`): at least three in ten of the headlines must name a country, city, people, government body or leader of that place. The Blocs of the Sources covering it play no part. A Story can have several places; about three in ten open Stories name no place (AI, crypto and company news mostly) and have none.

Choices made without the owner, each theirs to overrule:

- **The word.** The code, `places.toml` and this brief say "Desk". `GLOSSARY.md` rules out "Region", "Category" and "section" and does not yet have this term; the interface shows only the places' own names, so renaming touches no screen.
- **World** is every Story from outside the United States: the other places plus Africa, Latin America, Canada, Oceania and bodies such as the UN.
- **Europe and Eastern Europe do not overlap.** Poland, the Baltics, the Balkans, Ukraine and their neighbours are Eastern Europe; Russia is its own place; Turkey and Egypt are Middle East.
- **Only Stories filed under a Beat** are shown, as everywhere else in the home list.

**Local** was built on 2026-12-06, after the owner said how it should work: the place is typed in, with the towns and cities it may mean offered as it is typed, and can be changed when travelling.

- **Local Sources** are a list of their own, `local.toml`, written by hand like the Source list. Each names the town it is centred on and how far it covers, or says it covers its whole state. A local Source has no Perspective and its Articles join no Story, so Local is a list of Articles, not of Stories, and has no coverage bars or Briefings. The owner asked for Alabama: ABC 33/40, WVTM 13 (NBC), WBRC FOX6, AL.com and whatever else could be found. The list has 42 entries for 37 outlets.
- **The place** is kept in the database. Every town, city and county the Census Bureau lists is bundled (`src-tauri/data/us-places.tsv`), so finding a place and its neighbours calls no outside service (`docs/adr/0002`).
- **What is shown**, newest first, from the last week: Articles that name the place, its county or a town within 10 miles, with everything from the Sources that cover only that patch; then the same out to 25 miles; then the rest of what the covering Sources published.

Choices made without the owner, each theirs to overrule:

- **The distances**, 10 and 25 miles (`local::CLOSE_MILES`, `local::NEAR_MILES`).
- **Left out:** Bham Now, 1819 News and WBHM, which can only be read through Google News, where their feeds are mostly event listings, opinion pieces and national radio stories. The Montgomery Advertiser, The Tuscaloosa News and The Gadsden Times refuse the app outright.
- **Read through Google News:** the Shelby County Reporter, which refuses the app. It gives headlines without summaries, some cut short, and now and then a sponsored page.
- **Sport and opinion** are left out where a feed's links mark them, as for every Source.

Known weaknesses: a town whose name is also a person's or a thing's ("Vincent", "Clay", "Moody") can be matched wrongly; the last list is long and mixes state news with national filler from the same outlets; a place outside Alabama has no local Sources until some are added to `local.toml`.

## Behaviour

### Fetching

- Fetch at launch, then every 15 to 30 minutes while the app is open. There is no background process.
- News feeds only; leave out opinion and editorial feeds.
- English-language editions only. Known weakness: an outlet's English edition is aimed at foreigners and often differs from what it tells its home audience.
- An Article stores headline, summary and link. The link opens in the browser.

### Grouping

- Fully automatic. There are no manual fixes (move an Article, merge Stories) in the first version; add them once the owner sees how often grouping goes wrong.
- A Story closes once it has gone about two days without a new Article. A later development is a new Story.
- Stories are never deleted.
- Wire copy collapses into the Wire's own Article. Thirty outlets carrying one Reuters piece are one voice.
- A Story that fits none of the nine Beats is hidden but kept.

### Ranking

Home list order: most Blocs covering the Story first, then most Sources, then most recent. Rank on Blocs, not Article counts, because some Blocs have many more Sources than others.

### Starting Blocs

Twelve, plus the Wires as their own grouping. Each Source's country and funder are the base facts; a Bloc is a grouping on top, so a Bloc can be split without re-rating Sources.

| Bloc | Covers |
|---|---|
| United States | US outlets |
| Europe | UK and EU outlets |
| Russia | Russian outlets |
| Ukraine | Ukrainian outlets |
| China | Mainland Chinese outlets |
| Israel | Israeli outlets |
| Iran | Iranian outlets |
| Qatar-backed | Al Jazeera and similar |
| Saudi and UAE-backed | Al Arabiya, The National and similar |
| India | Indian outlets |
| Asia-Pacific | Japan, South Korea, Taiwan, Australia |
| Rest of world | Africa, Latin America, Southeast Asia, Turkey, Pakistan |

"Rest of world" is expected to be split first.

### Briefing rules

A Briefing covers: what happened, what the Perspectives agree on, where they differ, and what each emphasizes or omits. It must:

- link every claim to the Article it came from;
- give every disputed figure, such as a casualty count, with who claims it;
- report the disagreement and leave the verdict to the reader;
- name the Articles it saw only as summaries;
- show how many Articles it was written from and how many have arrived since, with a button to rewrite it.

The owner added on 2026-12-06 that a Briefing should be a comprehensive overview of the issue, not a short brief: enough that the reader has a clear picture of the Story before opening any Article. It should say what the different Sources are saying and what they are not saying, and separate what is established fact from what is claim or opinion. Separating fact from opinion is not ruling on who is right: a fact is what the Perspectives agree on or what is documented; everything else stays attributed to whoever says it.

## Screens

- **Home**: the ranked Story list, Beats down the side, a coverage bar by Bloc on each row, and a Blindspot section.
- **Story**: the Briefing on top, Articles grouped by Bloc beneath, and the Story's Silent Blocs.

Visual style was not discussed. Propose one and show it to the owner before building it out.

## First version: in and out

- **In**: read and unread, a saved list, search over headlines.
- **Out**: notifications, notes, sharing, sync between machines, adding Sources from inside the app, translation of native-language outlets, opinion pieces, Situations, a factuality score, phones.

## Still open

- **Which Sources.** Draft the list and have the owner correct it: about 20 for Stage 1, the full list for Stage 2.
- **Local Briefing quality.** The owner's Mac has 16 GB of memory, which limits Ollama to small models (`gemma4:26b` is installed but needs 18 GB). Whether a small model writes an acceptable Briefing is unknown until Stage 3.
- **Gaps after days closed.** Accepted for now; a small background fetcher is the later fix.
