// What the Rust core serves (src-tauri/src/home.rs): the home list, search
// results and the Source list. Times are seconds since 1970.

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
  lean: string | null;
  /** The Source's Stances on the Beats this Story is filed under. */
  stances: Stance[];
  articles: ArticleView[];
}

export interface Beat {
  id: string;
  name: string;
}

export interface Stance {
  /** The Beat's name. */
  beat: string;
  stance: string;
}

export interface StoryView {
  id: number;
  headline: string;
  latest_at: number;
  coverage: Coverage;
  voices: Voice[];
  /** Ids of the Beats the Story is filed under. */
  beats: string[];
  /** For a Blindspot: the id of the one Bloc covering it. */
  blindspot: string | null;
  saved: boolean;
  /** Never opened, or an Article has arrived since it was. */
  unread: boolean;
  /** Still taking Articles. A saved or searched-for Story may have closed. */
  open: boolean;
}

export interface FailingSource {
  source_name: string;
  error: string;
}

export interface HomeView {
  blocs: Bloc[];
  beats: Beat[];
  /** Open Stories filed under a Beat, and every saved Story, ranked. */
  stories: StoryView[];
  /** Open Stories that fit no Beat. They are kept but not listed. */
  hidden_count: number;
  source_count: number;
  updated_at: number | null;
  fetching: boolean;
  failing: FailingSource[];
}

/** One Source as the Sources screen shows it. */
export interface SourceView {
  name: string;
  country: string;
  funder: string;
  /** A Bloc id, or "wires". */
  bloc_id: string;
  state_affiliated: boolean;
  lean: string | null;
  stances: Stance[];
  feed_count: number;
  /** What went wrong at each feed whose latest fetch failed. */
  errors: string[];
  articles_this_week: number;
}
