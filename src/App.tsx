import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { Bloc, Coverage, HomeView, StoryView, Voice } from "./types";

const WIRES = "wires";

function plural(count: number, one: string, many = `${one}s`): string {
  return `${count} ${count === 1 ? one : many}`;
}

function ago(at: number, now: number): string {
  const minutes = Math.max(0, Math.round((now - at) / 60));
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${plural(minutes, "minute")} ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${plural(hours, "hour")} ago`;
  return `${plural(Math.round(hours / 24), "day")} ago`;
}

/** The coverage bar: one slot per Bloc in a fixed order, then the Wires. */
function CoverageBar({ coverage, blocs }: { coverage: Coverage; blocs: Bloc[] }) {
  const level = (sources: number) => (sources === 0 ? "silent" : sources === 1 ? "one" : "many");
  return (
    <span className="bar" role="img" aria-label={coverageInWords(coverage, blocs)}>
      {blocs.map((bloc, index) => {
        const sources = coverage.sources_by_bloc[index] ?? 0;
        return (
          <span
            key={bloc.id}
            className={`slot ${level(sources)}`}
            title={sources === 0 ? `${bloc.name}: silent` : `${bloc.name}: ${plural(sources, "Source")}`}
          />
        );
      })}
      <span
        className={`slot wires ${level(coverage.wires)}`}
        title={coverage.wires === 0 ? "Wires: none" : `Wires: ${coverage.wires}`}
      />
    </span>
  );
}

function coverageInWords(coverage: Coverage, blocs: Bloc[]): string {
  const covering = blocs.filter((_, index) => (coverage.sources_by_bloc[index] ?? 0) > 0).map((bloc) => bloc.name);
  const wires = coverage.wires > 0 ? ` and ${plural(coverage.wires, "Wire")}` : "";
  return covering.length === 0 ? `Covered by no Bloc${wires}` : `Covered by ${covering.join(", ")}${wires}`;
}

function Article({ voice, now }: { voice: Voice; now: number }) {
  return (
    <li className="voice">
      <span className="source" title={`${voice.country}. Funded by: ${voice.funder}`}>
        {voice.source_name}
        {voice.state_affiliated && <span className="state">State-affiliated</span>}
      </span>
      <ul>
        {voice.articles.map((article) => (
          <li key={article.url}>
            <a
              href={article.url}
              onClick={(event) => {
                event.preventDefault();
                void openUrl(article.url);
              }}
            >
              {article.headline}
            </a>
            <span className="when">{ago(article.published_at, now)}</span>
            {article.carried_by.length > 0 && (
              <span className="carried">Run as Wire copy by {article.carried_by.join(", ")}</span>
            )}
          </li>
        ))}
      </ul>
    </li>
  );
}

function Articles({ story, blocs, now }: { story: StoryView; blocs: Bloc[]; now: number }) {
  const groups = [...blocs.map((bloc) => ({ id: bloc.id, name: bloc.name })), { id: WIRES, name: "Wires" }]
    .map((group) => ({ ...group, voices: story.voices.filter((voice) => voice.bloc_id === group.id) }))
    .filter((group) => group.voices.length > 0);
  return (
    <div className="articles">
      {groups.map((group) => (
        <section key={group.id}>
          <h3>{group.name}</h3>
          <ul>
            {group.voices.map((voice) => (
              <Article key={voice.source_name} voice={voice} now={now} />
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}

function Story({ story, blocs, now }: { story: StoryView; blocs: Bloc[]; now: number }) {
  const [open, setOpen] = useState(false);
  const { coverage } = story;
  return (
    <li className={open ? "story open" : "story"}>
      <button type="button" className="row" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="text">
          <span className="headline">{story.headline}</span>
          <span className="meta">
            {plural(coverage.bloc_count, "Bloc")}, {plural(coverage.source_count, "Source")}, {ago(story.latest_at, now)}
          </span>
        </span>
        <CoverageBar coverage={coverage} blocs={blocs} />
      </button>
      {open && <Articles story={story} blocs={blocs} now={now} />}
    </li>
  );
}

function status(home: HomeView, now: number): string {
  const sources = plural(home.source_count, "Source");
  if (home.stories.length === 0) {
    return home.fetching
      ? `Fetching ${sources} for the first time. This takes about a minute.`
      : `No open Stories. Feeds are fetched while Bloodhound is open.`;
  }
  const open = `${home.stories.length} open, from ${sources}.`;
  if (home.fetching) return `${open} Fetching now…`;
  return home.updated_at === null ? open : `${open} Updated ${ago(home.updated_at, now)}`;
}

export default function App() {
  const [home, setHome] = useState<HomeView | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now() / 1000);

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

  if (problem) {
    return (
      <main>
        <p className="problem">Bloodhound could not read its Stories. {problem}</p>
      </main>
    );
  }
  if (!home) return <main />;

  return (
    <main>
      <header>
        <div className="title">
          <h1>Stories</h1>
          <p className="meta">{status(home, now)}</p>
        </div>
        <button type="button" className="update" disabled={home.fetching} onClick={() => void invoke("refresh_now")}>
          {home.fetching ? "Fetching…" : "Fetch now"}
        </button>
        <div className="codes" aria-hidden="true">
          {home.blocs.map((bloc) => (
            <span key={bloc.id} title={bloc.name}>
              {bloc.code}
            </span>
          ))}
          <span className="wires" title="Wires">
            W
          </span>
        </div>
      </header>

      <ol className="stories">
        {home.stories.map((story) => (
          <Story key={story.id} story={story} blocs={home.blocs} now={now} />
        ))}
      </ol>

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
        {home.failing.length > 0 && (
          <p className="failing">
            Could not fetch {home.failing.map((failure) => `${failure.source_name} (${failure.error})`).join(", ")}.
          </p>
        )}
      </footer>
    </main>
  );
}
