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

### Later: news by place

Asked for by the owner on 2026-12-06; not designed yet. Stories sorted by where they happen, alongside Beats: World, US, Europe, Russia, Asia, Middle East, Eastern Europe, and Local. Local is news for where the user is, found automatically or typed in by the user (they may be on a VPN).

Open before building:

- **The word.** `GLOSSARY.md` already rules out "Region" (it would be confused with Bloc) and "Category" and "section" (confused with Beat). The owner picks the term; "Desk" is one candidate.
- **How a Story gets its place.** From what the Story is about, never from the Bloc of the Sources covering it.
- **Local Sources.** The Source list is written by hand (`docs/adr/0001`), so Local needs a way to hold Sources per place without the app adding them itself.
- **Finding the user's location.** There is no server (`docs/adr/0002`). The operating system's location service or a typed place keeps it that way; looking up the IP address would call an outside service.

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
