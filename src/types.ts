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

/** Where in the world a Story happens. "Desk" is a working word. */
export interface Desk {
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
  /** Ids of the Desks the Story sits at: where it happens. */
  desks: string[];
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
  desks: Desk[];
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

// --- Briefings (src-tauri/src/briefing/mod.rs) -----------------------------

/** Whether an Article reports something as having happened, or as what somebody says. */
export type Kind = "event" | "claim";

export interface Point {
  kind: Kind;
  /** For a claim: who makes it. */
  who: string;
  text: string;
}

/** An Article a Briefing was written from. */
export interface ReadArticle {
  /** The number the Briefing cites it by. */
  number: number;
  source_name: string;
  /** A Bloc id, or "wires". */
  bloc_id: string;
  state_affiliated: boolean;
  headline: string;
  url: string;
  /** "summary": the writer saw only the feed's summary, not the Article's text. */
  seen: "full" | "summary";
  points: Point[];
}

export interface Statement {
  kind: Kind;
  text: string;
  /** Numbers of the Articles it rests on. */
  articles: number[];
}

export interface Dispute {
  question: string;
  sides: { who: string; says: string; articles: number[] }[];
}

export interface CitedFigure {
  figure: string;
  /** Who gives the number according to the Article; empty if the Article gives it itself. */
  who: string;
  article: number;
}

export interface BriefingView {
  writer: string;
  written_at: number;
  /** False while the disputes are still to come. */
  finished: boolean;
  /** How many Articles the Story had when the Briefing was written. */
  article_count: number;
  arrived_since: number;
  articles: ReadArticle[];
  overview: Statement[];
  disputes: Dispute[];
  figures: CitedFigure[];
}

export interface BriefingState {
  briefing: BriefingView | null;
  /** What the writer is doing, while it is writing this Story's Briefing. */
  writing: string | null;
  error: string | null;
  /** False for a Story with one Article: there is nothing to compare. */
  can_write: boolean;
  /** Whether the writer is a model on this computer, which takes minutes. */
  on_this_computer: boolean;
}

/** A model the paid Briefing writer can use. */
export interface PaidModel {
  id: string;
  name: string;
}

/** A model Ollama has on this computer. */
export interface LocalModel {
  name: string;
  /** About the memory the model holds while it writes. */
  gigabytes: number;
}

/** What the Settings screen shows (SettingsView in lib.rs). */
export interface SettingsView {
  writer: "local" | "paid";
  local_model: string;
  /** The models Ollama has; null when Ollama is not running. */
  local_models: LocalModel[] | null;
  paid_model: string;
  paid_models: PaidModel[];
  paid_key_kept: boolean;
  /** A model named when the app was started, which writes every Briefing. */
  model_override: string | null;
}

/** A town or city Local news can be shown for. */
export interface PlaceView {
  /** As kept: "Chelsea, AL". */
  short: string;
  /** As read: "Chelsea, Alabama". */
  label: string;
}

/** An Article from a local Source. */
export interface LocalArticle {
  url: string;
  headline: string;
  summary: string;
  source_name: string;
  published_at: number;
  /** The nearby town, city or county the Article names, if it names one. */
  named: string | null;
  /** How far that place is; null for a county and for the place itself. */
  miles: number | null;
}

export interface LocalSourceView {
  name: string;
  /** Why its last fetch failed; null when it worked. */
  problem: string | null;
}

/** What the Local screen shows (LocalView in local.rs). */
export interface LocalView {
  /** Where the owner has said they are; null until they say. */
  place: PlaceView | null;
  /** Articles about the place, its county or somewhere within `close_miles`, newest first. */
  here: LocalArticle[];
  /** Articles about places further out, up to `miles`. */
  near: LocalArticle[];
  /** The other Articles from the local Sources that cover the place. */
  rest: LocalArticle[];
  /** The local Sources that cover the place. */
  sources: LocalSourceView[];
  close_miles: number;
  miles: number;
  fetching: boolean;
  updated_at: number | null;
}
