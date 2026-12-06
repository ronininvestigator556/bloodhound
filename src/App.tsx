import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { HomeView, LocalView, SettingsView, SourceView, StoryView } from "./types";
import { BlocCodes, StoryList } from "./Stories";
import { Sources, sourcesStatus } from "./Sources";
import { Settings, settingsStatus } from "./Settings";
import { Local, localStatus } from "./Local";
import { ago, count, plural } from "./words";

/** What the main column shows. A Beat or a Desk is named by its id. */
type Place = "all" | "blindspots" | "saved" | "sources" | "settings" | "local" | { beat: string } | { desk: string };

/** The most Stories a search returns (SEARCH_LIMIT in home.rs). */
const SEARCH_LIMIT = 100;

function stories(count: number): string {
  return plural(count, "Story", "Stories");
}

/** A Story the home list shows: open and filed under a Beat. Saved Stories outlive that. */
function listed(story: StoryView): boolean {
  return story.open && story.beats.length > 0;
}

function fetched(home: HomeView, now: number): string {
  if (home.fetching) return " Fetching now…";
  return home.updated_at === null ? "" : ` Updated ${ago(home.updated_at, now)}.`;
}

export default function App() {
  const [home, setHome] = useState<HomeView | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now() / 1000);
  const [place, setPlace] = useState<Place>("all");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<StoryView[] | null>(null);
  const [sources, setSources] = useState<SourceView[] | null>(null);
  const [settings, setSettings] = useState<SettingsView | null>(null);
  const [local, setLocal] = useState<LocalView | null>(null);
  const [localProblem, setLocalProblem] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<HomeView>("home")
      .then((view) => {
        setHome(view);
        setProblem(null);
        setNow(Date.now() / 1000);
      })
      .catch((error) => setProblem(String(error)));
  }, []);

  useEffect(() => {
    load();
    const stopListening = listen("home-changed", load);
    const clock = setInterval(() => setNow(Date.now() / 1000), 60_000);
    return () => {
      void stopListening.then((stop) => stop());
      clearInterval(clock);
    };
  }, [load]);

  // Local news has its own fetch, so it is loaded apart from the Stories.
  const loadLocal = useCallback(() => {
    // A failure here is shown on the Local screen; it does not take the Stories away.
    invoke<LocalView>("local_news")
      .then((view) => {
        setLocal(view);
        setLocalProblem(null);
      })
      .catch((error) => setLocalProblem(String(error)));
  }, []);
  useEffect(() => {
    loadLocal();
    const stopListening = listen("local-changed", loadLocal);
    return () => void stopListening.then((stop) => stop());
  }, [loadLocal]);

  // Search as the words are typed, and again when a fetch brings new Articles.
  const words = query.trim();
  const updatedAt = home?.updated_at;
  useEffect(() => {
    if (words === "") {
      setResults(null);
      return;
    }
    let stale = false;
    const wait = setTimeout(() => {
      invoke<StoryView[]>("search", { query: words })
        .then((found) => !stale && setResults(found))
        .catch((error) => setProblem(String(error)));
    }, 200);
    return () => {
      stale = true;
      clearTimeout(wait);
    };
  }, [words, updatedAt]);

  const showingSources = place === "sources" && words === "";
  useEffect(() => {
    if (!showingSources) return;
    invoke<SourceView[]>("source_list")
      .then(setSources)
      .catch((error) => setProblem(String(error)));
  }, [showingSources, updatedAt]);

  const showingSettings = place === "settings" && words === "";
  const loadSettings = useCallback(() => {
    invoke<SettingsView>("settings")
      .then(setSettings)
      .catch((error) => setProblem(String(error)));
  }, []);
  useEffect(() => {
    if (showingSettings) loadSettings();
  }, [showingSettings, loadSettings]);

  const showingLocal = place === "local" && words === "";

  /** Changes a Story where it is shown, without waiting for the next fetch. */
  const change = useCallback((id: number, to: Partial<StoryView>) => {
    const apply = (list: StoryView[]) => list.map((story) => (story.id === id ? { ...story, ...to } : story));
    setHome((view) => view && { ...view, stories: apply(view.stories) });
    setResults((found) => found && apply(found));
  }, []);

  const onSaved = useCallback(
    (story: StoryView, saved: boolean) => {
      change(story.id, { saved });
      // A Story found by search may not be in the home list yet; loading again puts it on the saved list.
      invoke("set_saved", { storyId: story.id, saved })
        .then(load)
        .catch((error) => setProblem(String(error)));
    },
    [change, load],
  );

  const onRead = useCallback(
    (story: StoryView, read: boolean) => {
      change(story.id, { unread: !read });
      invoke("set_read", { storyId: story.id, read }).catch((error) => setProblem(String(error)));
    },
    [change],
  );

  const counts = useMemo(() => {
    const all = home?.stories.filter(listed) ?? [];
    return {
      all: all.length,
      beats: new Map(home?.beats.map((beat) => [beat.id, all.filter((story) => story.beats.includes(beat.id)).length])),
      desks: new Map(home?.desks.map((desk) => [desk.id, all.filter((story) => story.desks.includes(desk.id)).length])),
      blindspots: all.filter((story) => story.blindspot !== null).length,
      saved: home?.stories.filter((story) => story.saved).length ?? 0,
    };
  }, [home]);

  if (problem) {
    return (
      <main>
        <p className="problem">Bloodhound could not read its Stories. {problem}</p>
      </main>
    );
  }
  if (!home) return <main />;

  const go = (to: Place) => {
    setPlace(to);
    setQuery("");
    window.scrollTo(0, 0);
  };
  const at = (to: Place) => words === "" && JSON.stringify(place) === JSON.stringify(to);
  const link = (to: Place, name: string, total?: number) => (
    <li key={name}>
      <button type="button" aria-current={at(to) ? "page" : undefined} onClick={() => go(to)}>
        <span>{name}</span>
        {total !== undefined && <span className="count">{count(total)}</span>}
      </button>
    </li>
  );

  const sourceCount = plural(home.source_count, "Source");
  let key: string;
  let title: string;
  let status: string;
  let shown: StoryView[] = [];
  let empty = "";
  let showBeats = true;

  if (words !== "") {
    key = `search ${words}`;
    title = "Search";
    shown = results ?? [];
    status =
      results === null
        ? "Searching…"
        : results.length >= SEARCH_LIMIT
          ? `The first ${SEARCH_LIMIT} Stories that match “${words}”.`
          : `${stories(results.length)} ${results.length === 1 ? "matches" : "match"} “${words}”, open or closed.`;
    empty = results === null ? "" : "No Story has all of those words in one headline.";
  } else if (place === "sources") {
    key = "sources";
    title = "Sources";
    status = sources === null ? "" : sourcesStatus(sources);
  } else if (place === "settings") {
    key = "settings";
    title = "Settings";
    status = settings === null ? "" : settingsStatus(settings);
  } else if (place === "local") {
    key = "local";
    title = "Local";
    status = local === null ? "" : localStatus(local, now);
  } else if (place === "blindspots") {
    key = "blindspots";
    title = "Blindspots";
    shown = home.stories.filter((story) => listed(story) && story.blindspot !== null);
    status = `${stories(shown.length)} with at least three Articles, all from one Bloc.`;
    empty = "No Blindspots right now.";
  } else if (place === "saved") {
    key = "saved";
    title = "Saved";
    shown = home.stories.filter((story) => story.saved);
    status = `${stories(shown.length)}. A saved Story stays here after it closes.`;
    empty = "Nothing saved yet. Open a Story and choose Save to keep it here.";
  } else if (place === "all") {
    key = "all";
    title = "All Stories";
    shown = home.stories.filter(listed);
    status =
      shown.length === 0 && home.fetching
        ? `Fetching ${sourceCount} for the first time. This takes a few minutes.`
        : `${count(shown.length)} open, from ${sourceCount}.${fetched(home, now)}`;
    empty = home.fetching ? "" : "No open Stories. Feeds are fetched while Bloodhound is open.";
  } else if ("desk" in place) {
    const desk = home.desks.find((candidate) => candidate.id === place.desk);
    key = `desk ${place.desk}`;
    title = desk?.name ?? "";
    shown = home.stories.filter((story) => listed(story) && story.desks.includes(place.desk));
    status = `${count(shown.length)} open, by the places their headlines name.${fetched(home, now)}`;
    empty = `No open Stories name a place in ${title} right now.`;
  } else {
    const beat = home.beats.find((candidate) => candidate.id === place.beat);
    key = place.beat;
    title = beat?.name ?? "";
    shown = home.stories.filter((story) => listed(story) && story.beats.includes(place.beat));
    status = `${count(shown.length)} open.${fetched(home, now)}`;
    empty = `No open Stories are filed under ${title} right now.`;
    showBeats = false;
  }

  const failing = home.failing.length;
  /** A screen that is not a list of Stories. */
  const plain = showingSources || showingSettings || showingLocal;

  return (
    <div className="app">
      <aside className="side">
        <input
          type="search"
          className="search"
          placeholder="Search headlines"
          aria-label="Search headlines"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <nav aria-label="Lists">
          <ul>{link("all", "All Stories", counts.all)}</ul>
          <ul>{home.beats.map((beat) => link({ beat: beat.id }, beat.name, counts.beats.get(beat.id)))}</ul>
          <ul>
            {home.desks.map((desk) => link({ desk: desk.id }, desk.name, counts.desks.get(desk.id)))}
            {link("local", "Local", local?.place ? local.here.length : undefined)}
          </ul>
          <ul>
            {link("blindspots", "Blindspots", counts.blindspots)}
            {link("saved", "Saved", counts.saved)}
          </ul>
          <ul>
            {link("sources", "Sources")}
            {link("settings", "Settings")}
          </ul>
        </nav>
      </aside>

      <main>
        <header className={plain ? "plain" : undefined}>
          <div className="title">
            <h1>{title}</h1>
            <p className="meta">{status}</p>
          </div>
          {showingLocal
            ? local?.place && (
                <button
                  type="button"
                  className="quiet"
                  disabled={local.fetching}
                  onClick={() => void invoke("refresh_local_now")}
                >
                  {local.fetching ? "Fetching…" : "Fetch now"}
                </button>
              )
            : !showingSettings && (
                <button
                  type="button"
                  className="quiet"
                  disabled={home.fetching}
                  onClick={() => void invoke("refresh_now")}
                >
                  {home.fetching ? "Fetching…" : "Fetch now"}
                </button>
              )}
          {!plain && <BlocCodes blocs={home.blocs} />}
        </header>

        {showingSettings ? (
          settings && <Settings settings={settings} onChanged={loadSettings} />
        ) : showingLocal ? (
          localProblem ? (
            <p className="empty">Bloodhound could not read the local news. {localProblem}</p>
          ) : (
            local && <Local local={local} now={now} onChanged={loadLocal} />
          )
        ) : showingSources ? (
          sources && <Sources sources={sources} blocs={home.blocs} />
        ) : (
          <StoryList
            key={key}
            stories={shown}
            blocs={home.blocs}
            beats={showBeats ? home.beats : null}
            now={now}
            empty={empty}
            onSaved={onSaved}
            onRead={onRead}
          />
        )}

        {!plain && (
          <footer>
            <ul className="legend">
              <li>
                <span className="slot many" /> Two or more Sources
              </li>
              <li>
                <span className="slot one" /> One Source
              </li>
              <li>
                <span className="slot silent" /> Silent Bloc
              </li>
              <li>
                <span className="slot wires many" /> Wires
              </li>
            </ul>
            {home.hidden_count > 0 && (
              <p className="aside">
                {stories(home.hidden_count)} that fit no Beat {home.hidden_count === 1 ? "is" : "are"} not listed.
                Search still finds them.
              </p>
            )}
            {failing > 0 && (
              <p className="aside">
                {failing <= 3
                  ? `Could not fetch ${home.failing.map((failure) => failure.source_name).join(", ")}.`
                  : `Could not fetch ${plural(failing, "feed")}.`}{" "}
                <button type="button" className="inline" onClick={() => go("sources")}>
                  See Sources
                </button>
              </p>
            )}
          </footer>
        )}
      </main>
    </div>
  );
}
