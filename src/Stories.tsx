import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { Beat, Bloc, Coverage, StoryView, Voice } from "./types";
import { WIRES, ago, capital, plural } from "./words";
import { Briefing } from "./Briefing";

/** How many Stories a list shows before "Show more". */
const PAGE = 200;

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

/** The Bloc codes that sit above the coverage bars. */
export function BlocCodes({ blocs }: { blocs: Bloc[] }) {
  return (
    <div className="codes" aria-hidden="true">
      {blocs.map((bloc) => (
        <span key={bloc.id} title={bloc.name}>
          {bloc.code}
        </span>
      ))}
      <span className="wires" title="Wires">
        W
      </span>
    </div>
  );
}

/** The rest of a Source's Perspective, after its Bloc. */
export function Perspective({ source }: { source: Pick<Voice, "state_affiliated" | "lean" | "stances"> }) {
  return (
    <>
      {source.state_affiliated && <span className="tag">State-affiliated</span>}
      {source.lean && <span className="tag">{capital(source.lean)}</span>}
      {source.stances.map((stance) => (
        <span key={stance.beat} className="tag">
          {stance.beat}: {stance.stance}
        </span>
      ))}
    </>
  );
}

function Articles({ voice, now }: { voice: Voice; now: number }) {
  return (
    <li className="voice">
      <span className="source" title={`${voice.country}. Funded by: ${voice.funder}`}>
        {voice.source_name}
        <Perspective source={voice} />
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

interface Actions {
  onSaved: (story: StoryView, saved: boolean) => void;
  onRead: (story: StoryView, read: boolean) => void;
}

function Opened({
  story,
  blocs,
  now,
  onSaved,
  onMarkUnread,
}: {
  story: StoryView;
  blocs: Bloc[];
  now: number;
  onSaved: Actions["onSaved"];
  onMarkUnread: () => void;
}) {
  const groups = [...blocs.map((bloc) => ({ id: bloc.id, name: bloc.name })), { id: WIRES, name: "Wires" }]
    .map((group) => ({ ...group, voices: story.voices.filter((voice) => voice.bloc_id === group.id) }))
    .filter((group) => group.voices.length > 0);
  const silent = blocs.filter((_, index) => (story.coverage.sources_by_bloc[index] ?? 0) === 0);
  return (
    <div className="opened">
      <div className="actions">
        <button
          type="button"
          className="quiet"
          aria-pressed={story.saved}
          title={story.saved ? "Take this Story off the saved list" : "Keep this Story on the saved list after it closes"}
          onClick={() => onSaved(story, !story.saved)}
        >
          {story.saved ? "Saved" : "Save"}
        </button>
        <button type="button" className="quiet" onClick={onMarkUnread}>
          Mark unread
        </button>
      </div>
      <Briefing storyId={story.id} blocs={blocs} now={now} />
      <div className="articles">
        {groups.map((group) => (
          <section key={group.id}>
            <h3>{group.name}</h3>
            <ul>
              {group.voices.map((voice) => (
                <Articles key={voice.source_name} voice={voice} now={now} />
              ))}
            </ul>
          </section>
        ))}
        <section className="silent-blocs">
          <h3>Silent Blocs</h3>
          <p>{silent.length === 0 ? "None. Every Bloc has an Article." : silent.map((bloc) => bloc.name).join(", ")}</p>
        </section>
      </div>
    </div>
  );
}

function Story({
  story,
  blocs,
  beats,
  now,
  onSaved,
  onRead,
}: { story: StoryView; blocs: Bloc[]; beats: Beat[] | null; now: number } & Actions) {
  const [open, setOpen] = useState(false);
  const { coverage } = story;
  const filed = beats?.filter((beat) => story.beats.includes(beat.id)).map((beat) => beat.name) ?? [];
  const only = story.blindspot && blocs.find((bloc) => bloc.id === story.blindspot)?.name;

  const toggle = () => {
    if (!open && story.unread) onRead(story, true);
    setOpen(!open);
  };

  return (
    <li className={["story", open && "open", story.unread && "unread"].filter(Boolean).join(" ")}>
      <button type="button" className="row" aria-expanded={open} onClick={toggle}>
        <span className="text">
          <span className="headline">
            {story.unread && <span className="sr-only">Unread. </span>}
            {story.headline}
          </span>
          <span className="meta">
            {only && <span className="blindspot">Blindspot: only {only}</span>}
            {filed.length > 0 && <span>{filed.join(", ")}</span>}
            <span>
              {plural(coverage.bloc_count, "Bloc")}, {plural(coverage.source_count, "Source")},{" "}
              {ago(story.latest_at, now)}
            </span>
            {story.saved && <span>Saved</span>}
          </span>
        </span>
        <CoverageBar coverage={coverage} blocs={blocs} />
      </button>
      {open && (
        <Opened
          story={story}
          blocs={blocs}
          now={now}
          onSaved={onSaved}
          onMarkUnread={() => {
            onRead(story, false);
            setOpen(false);
          }}
        />
      )}
    </li>
  );
}

/** A ranked list of Stories. `beats` is given where each row should say which Beats it is filed under. */
export function StoryList({
  stories,
  blocs,
  beats,
  now,
  empty,
  onSaved,
  onRead,
}: { stories: StoryView[]; blocs: Bloc[]; beats: Beat[] | null; now: number; empty: string } & Actions) {
  const [shown, setShown] = useState(PAGE);
  if (stories.length === 0) return <p className="empty">{empty}</p>;
  return (
    <>
      <ol className="stories">
        {stories.slice(0, shown).map((story) => (
          <Story key={story.id} story={story} blocs={blocs} beats={beats} now={now} onSaved={onSaved} onRead={onRead} />
        ))}
      </ol>
      {stories.length > shown && (
        <button type="button" className="quiet more" onClick={() => setShown(shown + PAGE)}>
          Show {Math.min(PAGE, stories.length - shown)} more of {plural(stories.length - shown, "Story", "Stories")}
        </button>
      )}
    </>
  );
}
