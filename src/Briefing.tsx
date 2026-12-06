import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { Bloc, BriefingState, BriefingView, ReadArticle } from "./types";
import { WIRES, ago, plural } from "./words";

/** The Articles a statement rests on, as numbered links to them. */
function Cites({ numbers, articles }: { numbers: number[]; articles: ReadArticle[] }) {
  return (
    <span className="cites">
      {numbers.map((number) => {
        const article = articles[number - 1];
        if (!article) return null;
        return (
          <a
            key={number}
            className="cite"
            href={article.url}
            title={`${article.source_name}: ${article.headline}`}
            onClick={(event) => {
              event.preventDefault();
              void openUrl(article.url);
            }}
          >
            {number}
          </a>
        );
      })}
    </span>
  );
}

function Written({ briefing, blocs }: { briefing: BriefingView; blocs: Bloc[] }) {
  const { articles } = briefing;
  const groups = [...blocs.map((bloc) => ({ id: bloc.id, name: bloc.name })), { id: WIRES, name: "Wires" }]
    .map((group) => ({ ...group, articles: articles.filter((article) => article.bloc_id === group.id) }))
    .filter((group) => group.articles.length > 0);
  return (
    <>
      {briefing.overview.length > 0 && (
        <section>
          <h3>What happened</h3>
          <ul className="statements">
            {briefing.overview.map((statement, index) => (
              <li key={index}>
                {statement.kind === "claim" && <span className="claim">Claim</span>}
                {statement.text}
                <Cites numbers={statement.articles} articles={articles} />
              </li>
            ))}
          </ul>
        </section>
      )}

      {briefing.disputes.length > 0 && (
        <section>
          <h3>Disputed</h3>
          <ul className="disputes">
            {briefing.disputes.map((dispute, index) => (
              <li key={index}>
                <p className="question">{dispute.question}</p>
                <ul>
                  {dispute.sides.map((side, at) => (
                    <li key={at}>
                      <span className="who">{side.who}:</span> {side.says}
                      <Cites numbers={side.articles} articles={articles} />
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ul>
        </section>
      )}

      {briefing.figures.length > 0 && (
        <section>
          <h3>Figures, and who gives them</h3>
          <ul className="statements">
            {briefing.figures.map((figure, index) => (
              <li key={index}>
                {figure.figure}
                <span className="by">
                  {figure.who ? `given by ${figure.who}` : `given by ${articles[figure.article - 1]?.source_name}`}
                </span>
                <Cites numbers={[figure.article]} articles={articles} />
              </li>
            ))}
          </ul>
        </section>
      )}

      <section>
        <h3>What each Bloc's Sources report</h3>
        <div className="reports">
          {groups.map((group) => (
            <div key={group.id} className="report">
              <h4>{group.name}</h4>
              {group.articles.map((article) => (
                <div key={article.number} className="read">
                  <p className="source">
                    <Cites numbers={[article.number]} articles={articles} />
                    {article.source_name}
                    {article.state_affiliated && <span className="tag">State-affiliated</span>}
                    {article.seen === "summary" && <span className="tag">Summary only</span>}
                  </p>
                  <ul className="statements">
                    {article.points.map((point, index) => (
                      <li key={index}>
                        {point.kind === "claim" && <span className="claim">Claim</span>}
                        {point.text}
                      </li>
                    ))}
                  </ul>
                </div>
              ))}
            </div>
          ))}
        </div>
      </section>
    </>
  );
}

/** How the Briefing came to be: what it was written from, by what, and what it missed. */
function colophon(briefing: BriefingView, now: number): string {
  const summaries = briefing.articles.filter((article) => article.seen === "summary").map((a) => a.source_name);
  const from = `Written from ${briefing.articles.length} of ${plural(briefing.article_count, "Article")} by ${briefing.writer}, ${ago(briefing.written_at, now)}.`;
  const seen =
    summaries.length === 0 ? "" : ` Seen only as ${summaries.length === 1 ? "a summary" : "summaries"}: ${summaries.join(", ")}.`;
  const since =
    briefing.arrived_since === 0
      ? ""
      : ` ${plural(briefing.arrived_since, "Article")} ${briefing.arrived_since === 1 ? "has" : "have"} arrived since.`;
  return from + seen + since;
}

/**
 * A Story's Briefing. It is written when the Story is first opened, never
 * ahead of time, and kept; "Rewrite" writes it again from today's Articles.
 */
export function Briefing({ storyId, blocs, now }: { storyId: number; blocs: Bloc[]; now: number }) {
  const [state, setState] = useState<BriefingState | null>(null);
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    let gone = false;
    let asked = false;
    const load = () => {
      invoke<BriefingState>("briefing", { storyId })
        .then((next) => {
          if (gone) return;
          setState(next);
          // Opening a Story asks for its Briefing once. If the writer is then
          // called away to another Story, the reader asks again by hand.
          if (!asked && !next.briefing && !next.writing && !next.error && next.can_write) {
            asked = true;
            void invoke("write_briefing", { storyId });
          }
        })
        .catch((error) => setProblem(String(error)));
    };
    load();
    const changed = listen<number>("briefing-changed", (event) => event.payload === storyId && load());
    const fetched = listen("home-changed", load);
    return () => {
      gone = true;
      void changed.then((stop) => stop());
      void fetched.then((stop) => stop());
    };
  }, [storyId]);

  if (problem) return <p className="briefing note">Could not load the Briefing. {problem}</p>;
  if (!state || !state.can_write) return null;
  const { briefing, writing, error } = state;
  const write = () => void invoke("write_briefing", { storyId });

  return (
    <div className="briefing">
      <div className="briefing-head">
        <h3>Briefing</h3>
        <p className="meta" aria-live="polite">
          {writing
            ? `${writing}…${state.on_this_computer ? " A Briefing takes a few minutes on this computer." : ""}`
            : error
              ? `Could not write the Briefing. ${error}`
              : briefing
                ? colophon(briefing, now)
                : "No Briefing yet. The writer was called to another Story."}
        </p>
        {!writing && (
          <button type="button" className="quiet" onClick={write}>
            {error ? "Try again" : briefing ? "Rewrite" : "Write Briefing"}
          </button>
        )}
      </div>
      {briefing && <Written briefing={briefing} blocs={blocs} />}
    </div>
  );
}
