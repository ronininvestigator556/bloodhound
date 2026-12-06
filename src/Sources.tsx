import type { Bloc, SourceView } from "./types";
import { Perspective } from "./Stories";
import { WIRES, count, plural } from "./words";

export function sourcesStatus(sources: SourceView[]): string {
  const wires = sources.filter((source) => source.bloc_id === WIRES).length;
  const failing = sources.filter((source) => source.errors.length > 0).length;
  const silent = sources.filter(
    (source) => source.feed_count > 0 && source.errors.length === 0 && source.articles_this_week === 0,
  ).length;
  const total = `${plural(sources.length - wires, "Source")} and ${plural(wires, "Wire")}.`;
  const health =
    failing === 0 ? "Every feed fetched on the last try." : `${plural(failing, "Source")} could not be fetched.`;
  const quiet = silent === 0 ? "" : ` ${plural(silent, "Source")} fetched but had no Articles this week.`;
  return `${total} ${health}${quiet}`;
}

/** The Source list, by Bloc, with each Source's Perspective and whether it fetches. */
export function Sources({ sources, blocs }: { sources: SourceView[]; blocs: Bloc[] }) {
  const groups = [...blocs.map((bloc) => ({ id: bloc.id, name: bloc.name })), { id: WIRES, name: "Wires" }]
    .map((group) => ({ ...group, sources: sources.filter((source) => source.bloc_id === group.id) }))
    .filter((group) => group.sources.length > 0);
  return (
    <div className="sources">
      <p className="note">
        A Source's Perspective is its Bloc, its Lean, whether it is State-affiliated, and its Stances. Each one is a
        judgment made by hand and kept in sources.toml.
      </p>
      {groups.map((group) => (
        <section key={group.id}>
          <h2>
            {group.name}
            <span className="meta">{count(group.sources.length)}</span>
          </h2>
          <table>
            <thead>
              <tr>
                <th scope="col">{group.id === WIRES ? "Wire" : "Source"}</th>
                <th scope="col">Country and funder</th>
                <th scope="col">Perspective</th>
                <th scope="col" className="number">
                  Articles this week
                </th>
              </tr>
            </thead>
            <tbody>
              {group.sources.map((source) => (
                <tr key={source.name} className={source.errors.length > 0 ? "failing-source" : undefined}>
                  <th scope="row">
                    {source.name}
                    {source.feed_count === 0 && <span className="funder">No feed. Seen only as Wire copy.</span>}
                    {source.errors.map((error, index) => (
                      <span key={index} className="error">
                        Could not fetch: {error}
                      </span>
                    ))}
                  </th>
                  <td>
                    {source.country}
                    <span className="funder">{source.funder}</span>
                  </td>
                  <td className="perspective">
                    <Perspective source={source} />
                  </td>
                  <td className="number">{count(source.articles_this_week)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      ))}
    </div>
  );
}
