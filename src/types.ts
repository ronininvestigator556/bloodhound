// The home list as the Rust core serves it (src-tauri/src/home.rs).
// Times are seconds since 1970.

export interface Bloc {
  id: string;
  name: string;
  /** Short label above the coverage bar. */
  code: string;
}

export interface Coverage {
  /** Sources per Bloc, in the order of HomeView.blocs. Zero is a Silent Bloc. */
  sources_by_bloc: number[];
  wires: number;
  bloc_count: number;
  source_count: number;
}

export interface ArticleView {
  headline: string;
  url: string;
  published_at: number;
  /** For a Wire's Article: the Sources that ran it as Wire copy. */
  carried_by: string[];
}

/** One Source's Articles in a Story. */
export interface Voice {
  source_name: string;
  country: string;
  funder: string;
  /** A Bloc id, or "wires". */
  bloc_id: string;
  state_affiliated: boolean;
  articles: ArticleView[];
}

export interface StoryView {
  id: number;
  headline: string;
  latest_at: number;
  coverage: Coverage;
  voices: Voice[];
}

export interface FailingSource {
  source_name: string;
  error: string;
}

export interface HomeView {
  blocs: Bloc[];
  stories: StoryView[];
  source_count: number;
  updated_at: number | null;
  fetching: boolean;
  failing: FailingSource[];
}
