import { useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { LocalArticle, LocalView, PlaceView } from "./types";
import { ago, plural } from "./words";

/** What Local news is being shown, in a sentence for the top of the screen. */
export function localStatus(local: LocalView, now: number): string {
  if (!local.place) return "News from the place you are in.";
  const from = `From ${plural(local.sources.length, "local Source")} that ${local.sources.length === 1 ? "covers" : "cover"} ${local.place.label}.`;
  if (local.fetching) return `${from} Fetching now…`;
  return local.updated_at === null ? from : `${from} Updated ${ago(local.updated_at, now)}.`;
}

/** The field the place is typed into, with the places it may mean listed under it. */
function PlaceField({ place, onChosen }: { place: PlaceView | null; onChosen: (place: PlaceView) => void }) {
  const [typed, setTyped] = useState(place?.label ?? "");
  const [offered, setOffered] = useState<PlaceView[] | null>(null);
  const [active, setActive] = useState(0);
  const field = useRef<HTMLInputElement>(null);
  const listId = useId();

  useEffect(() => setTyped(place?.label ?? ""), [place?.label]);

  // Look places up as the name is typed; nothing is looked up for the name already chosen.
  const searching = offered !== null;
  useEffect(() => {
    if (!searching) return;
    let stale = false;
    const wait = setTimeout(() => {
      invoke<PlaceView[]>("suggest_places", { typed })
        .then((places) => {
          if (stale) return;
          setOffered(places);
          setActive(0);
        })
        .catch(() => !stale && setOffered([]));
    }, 120);
    return () => {
      stale = true;
      clearTimeout(wait);
    };
  }, [typed, searching]);

  const close = () => {
    setOffered(null);
    setTyped(place?.label ?? "");
  };
  const choose = (chosen: PlaceView) => {
    setOffered(null);
    setTyped(chosen.label);
    field.current?.blur();
    onChosen(chosen);
  };

  const open = offered !== null && typed.trim() !== "";
  return (
    <div className="place">
      <label htmlFor={`${listId}-field`}>Place</label>
      <div className="combo">
        <input
          ref={field}
          id={`${listId}-field`}
          type="text"
          role="combobox"
          aria-expanded={open}
          aria-controls={listId}
          aria-autocomplete="list"
          aria-activedescendant={open && offered[active] ? `${listId}-${active}` : undefined}
          autoComplete="off"
          spellCheck={false}
          placeholder="Town or city, such as Birmingham, Alabama"
          value={typed}
          onFocus={(event) => event.target.select()}
          onChange={(event) => {
            setTyped(event.target.value);
            setOffered((now) => now ?? []);
          }}
          onBlur={close}
          onKeyDown={(event) => {
            if (!open) return;
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              event.preventDefault();
              const step = event.key === "ArrowDown" ? 1 : -1;
              setActive((at) => Math.min(Math.max(at + step, 0), offered.length - 1));
            } else if (event.key === "Enter" && offered[active]) {
              choose(offered[active]);
            } else if (event.key === "Escape") {
              close();
            }
          }}
        />
        {open && (
          <ul id={listId} role="listbox" className="options">
            {offered.map((option, at) => (
              <li
                key={option.short}
                id={`${listId}-${at}`}
                role="option"
                aria-selected={at === active}
                // The field keeps the keyboard; pressing an option must not blur it first.
                onMouseDown={(event) => event.preventDefault()}
                onMouseEnter={() => setActive(at)}
                onClick={() => choose(option)}
              >
                {option.label}
              </li>
            ))}
            {offered.length === 0 && <li className="none">No town or city in the United States starts like that.</li>}
          </ul>
        )}
      </div>
    </div>
  );
}

function where(article: LocalArticle): string | null {
  if (article.named === null) return null;
  if (article.miles === null || article.miles < 1) return article.named;
  return `${article.named}, ${plural(article.miles, "mile")} away`;
}

function Articles({ articles, now }: { articles: LocalArticle[]; now: number }) {
  return (
    <ul className="local-articles">
      {articles.map((article) => {
        const named = where(article);
        return (
          <li key={article.url}>
            <a
              className="headline"
              href={article.url}
              onClick={(event) => {
                event.preventDefault();
                void openUrl(article.url);
              }}
            >
              {article.headline}
            </a>
            {article.summary && <p className="summary">{article.summary}</p>}
            <p className="meta">
              {named && <span className="named">{named}</span>}
              <span>{article.source_name}</span>
              <span>{ago(article.published_at, now)}</span>
            </p>
          </li>
        );
      })}
    </ul>
  );
}

/** Local: news from the Sources that cover the place the owner is in. */
export function Local({ local, now, onChanged }: { local: LocalView; now: number; onChanged: () => void }) {
  const [problem, setProblem] = useState<string | null>(null);
  const { place, here, near, rest, sources } = local;

  const choose = (chosen: PlaceView) => {
    setProblem(null);
    invoke("set_local_place", { place: chosen.short })
      .then(onChanged)
      .catch((error) => setProblem(String(error)));
  };

  const town = place?.short.split(",")[0] ?? "";
  const failing = sources.filter((source) => source.problem !== null);
  const waiting = local.fetching && here.length + near.length + rest.length === 0;

  return (
    <div className="local">
      <PlaceField place={place} onChosen={choose} />
      {problem && <p className="warning">{problem}</p>}

      {!place ? (
        <p className="empty">
          Type the town or city you are in. Local shows its news and the news of the places around it, and you can
          change it whenever you travel.
        </p>
      ) : sources.length === 0 ? (
        <p className="empty">
          No local Source covers {place.label} yet. Bloodhound's local Sources are in Alabama so far; more are added in
          the file local.toml.
        </p>
      ) : waiting ? (
        <p className="empty">Fetching {plural(sources.length, "local Source")} for the first time.</p>
      ) : (
        <>
          <section>
            <h2>{town} and close by</h2>
            <p className="note">
              Articles that name {town}, its county or a town within {local.close_miles} miles, and everything from the
              Sources that cover only this patch.
            </p>
            {here.length > 0 ? (
              <Articles articles={here} now={now} />
            ) : (
              <p className="empty">Nothing from this close in the last week.</p>
            )}
          </section>
          {near.length > 0 && (
            <section>
              <h2>Within {local.miles} miles</h2>
              <Articles articles={near} now={now} />
            </section>
          )}
          {rest.length > 0 && (
            <section>
              <h2>Also from these Sources</h2>
              <Articles articles={rest} now={now} />
            </section>
          )}
          <footer>
            <p>Local Sources: {sources.map((source) => source.name).join(", ")}.</p>
            {failing.length > 0 && (
              <p className="aside">Could not fetch {failing.map((source) => source.name).join(", ")}.</p>
            )}
          </footer>
        </>
      )}
    </div>
  );
}
