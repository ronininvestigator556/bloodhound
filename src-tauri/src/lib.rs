//! Bloodhound's core: fetch feeds, collapse Wire copy, group Articles into
//! Stories, file them under Beats, write Briefings and serve the interface
//! what it draws.

pub mod beats;
pub mod briefing;
pub mod desks;
pub mod embed;
pub mod feed;
pub mod gazetteer;
pub mod grouping;
pub mod home;
pub mod local;
pub mod pipeline;
pub mod ranking;
pub mod reader;
pub mod secrets;
pub mod settings;
pub mod sources;
pub mod store;
pub mod text;
pub mod wire;

use anyhow::{Context, Result, anyhow};
use beats::{Examples, Filer, FilingRules};
use briefing::anthropic::{self, Claude};
use briefing::ollama::{self, Ollama};
use briefing::{Briefing, BriefingView, Notes, Seen, Step, Writer};
use embed::ModelEmbedder;
use gazetteer::Gazetteer;
use grouping::Rules;
use local::LocalSources;
use serde::Serialize;
use settings::{Settings, WriterChoice};
use sources::SourceList;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use store::{Store, StoredArticle, StoredNotes};
use tauri::path::BaseDirectory;
use tauri::{AppHandle, Emitter, Manager};

/// Feeds are fetched at launch and then this often while the app is open.
const FETCH_EVERY: Duration = Duration::from_secs(20 * 60);
/// Told to the interface whenever the home list may have changed.
const HOME_CHANGED: &str = "home-changed";
/// Told to the interface, with the Story's id, whenever a Briefing or the
/// writing of one has moved on.
const BRIEFING_CHANGED: &str = "briefing-changed";
/// Told to the interface whenever the Local screen may have changed.
const LOCAL_CHANGED: &str = "local-changed";
/// The most places offered for what has been typed into the place field.
const PLACES_OFFERED: usize = 8;
/// Feeds carry items up to a week old, so Stories that recent are filed.
const FILE_BACK_SECS: i64 = 7 * 24 * 3600;
/// Set to the name of another model Ollama has, to try it as the Briefing writer.
const MODEL_OVERRIDE: &str = "BLOODHOUND_BRIEFING_MODEL";

/// The grouping model, and what it has been told each Beat looks like.
struct Model {
    embedder: ModelEmbedder,
    filer: Filer,
}

/// The Briefing being written. There is one at a time: the local model
/// does one thing at once, and a Story opened later takes its place.
struct Writing {
    story_id: i64,
    /// What the writer is doing, in words for the interface.
    stage: String,
    /// The Briefing so far, once the overview is written.
    draft: Option<Briefing>,
}

struct App {
    sources: SourceList,
    local_sources: LocalSources,
    local_fetching: AtomicBool,
    /// What the last fetch of the local Sources came to.
    local_fetched: Mutex<local::Fetched>,
    store: Mutex<Store>,
    /// Loaded on first use; it takes a moment.
    model: Mutex<Option<Model>>,
    model_dir: PathBuf,
    fetching: AtomicBool,
    writing: Mutex<Option<Writing>>,
    /// Counts requests for a Briefing. A writer whose number is no longer
    /// the latest stops at its next step.
    writing_turn: AtomicU64,
    /// Why the last attempt at a Story's Briefing failed, by Story.
    briefing_errors: Mutex<HashMap<i64, String>>,
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64)
}

/// One round: fetch every feed, then store and place what is new.
async fn refresh(app: Arc<App>) -> Result<pipeline::Intake> {
    let results = feed::fetch_all(&app.sources, now()).await;
    tauri::async_runtime::spawn_blocking(move || {
        let mut model = app.model.lock().unwrap();
        if model.is_none() {
            let mut embedder = ModelEmbedder::load(&app.model_dir)?;
            let filer = Filer::new(&Examples::bundled()?, &mut embedder, FilingRules::default())?;
            *model = Some(Model { embedder, filer });
        }
        let model = model.as_mut().expect("just loaded");
        let mut store = app.store.lock().unwrap();
        let intake = pipeline::take_in(&mut store, &app.sources, &mut model.embedder, &results, Rules::default(), now())?;
        pipeline::file_under_beats(&mut store, &model.filer, now() - FILE_BACK_SECS)?;
        Ok(intake)
    })
    .await
    .context("the refresh was interrupted")?
}

/// Runs a round unless one is already running, and tells the interface when
/// it starts and ends.
async fn refresh_and_announce(handle: AppHandle, app: Arc<App>) {
    if app.fetching.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = handle.emit(HOME_CHANGED, ());
    if let Err(error) = refresh(app.clone()).await {
        eprintln!("refresh failed: {error:#}");
    }
    app.fetching.store(false, Ordering::SeqCst);
    let _ = handle.emit(HOME_CHANGED, ());
}

/// Fetches the local Sources that cover where the owner is, and stores
/// what is new. Does nothing until the owner has said where they are.
async fn refresh_local(app: Arc<App>) -> Result<()> {
    let place = with_store(&app, |store, _| Ok(local::place(store, Gazetteer::bundled())?.cloned()))
        .await
        .map_err(|error| anyhow!(error))?;
    let Some(place) = place else { return Ok(()) };
    let feeds: Vec<(String, String)> = app
        .local_sources
        .covering(&place)
        .into_iter()
        .flat_map(|source| source.source.feeds.iter().map(|feed| (source.source.id.clone(), feed.clone())))
        .collect();
    if feeds.is_empty() {
        return Ok(());
    }
    let results = feed::fetch_feeds(feeds, now()).await;
    let keeper = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut fetched = local::Fetched { at: Some(now()), ..Default::default() };
        let mut store = keeper.store.lock().unwrap();
        store.atomically(|store| {
            for result in &results {
                match &result.outcome {
                    Ok(articles) => {
                        for article in articles {
                            store.add_local_article(article, now())?;
                        }
                    }
                    Err(problem) => {
                        fetched.problems.insert(result.source_id.clone(), problem.clone());
                    }
                }
            }
            store.forget_local_articles(now() - FILE_BACK_SECS)
        })?;
        *keeper.local_fetched.lock().unwrap() = fetched;
        Ok(())
    })
    .await
    .context("the local fetch was interrupted")?
}

/// Runs a local fetch unless one is already running, and tells the
/// interface when it starts and ends.
async fn refresh_local_and_announce(handle: AppHandle, app: Arc<App>) {
    if app.local_fetching.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = handle.emit(LOCAL_CHANGED, ());
    if let Err(error) = refresh_local(app.clone()).await {
        eprintln!("local refresh failed: {error:#}");
    }
    app.local_fetching.store(false, Ordering::SeqCst);
    let _ = handle.emit(LOCAL_CHANGED, ());
}

#[tauri::command]
async fn local_news(app: tauri::State<'_, Arc<App>>) -> Result<local::LocalView, String> {
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let store = app.store.lock().unwrap();
        let fetched = app.local_fetched.lock().unwrap().clone();
        let fetching = app.local_fetching.load(Ordering::SeqCst);
        local::view(&store, &app.local_sources, Gazetteer::bundled(), &fetched, fetching, now())
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| format!("{error:#}"))
}

/// The towns and cities that what has been typed may mean.
#[tauri::command]
fn suggest_places(typed: String) -> Vec<local::PlaceView> {
    Gazetteer::bundled().suggest(&typed, PLACES_OFFERED).into_iter().map(Into::into).collect()
}

/// Keeps where the owner is and fetches that place's local Sources.
#[tauri::command]
async fn set_local_place(handle: AppHandle, app: tauri::State<'_, Arc<App>>, place: String) -> Result<(), String> {
    with_store(app.inner(), move |store, _| local::set_place(store, Gazetteer::bundled(), &place)).await?;
    tauri::async_runtime::spawn(refresh_local_and_announce(handle, app.inner().clone()));
    Ok(())
}

#[tauri::command]
async fn refresh_local_now(handle: AppHandle, app: tauri::State<'_, Arc<App>>) -> Result<(), String> {
    refresh_local_and_announce(handle, app.inner().clone()).await;
    Ok(())
}

#[tauri::command]
async fn home(app: tauri::State<'_, Arc<App>>) -> Result<home::HomeView, String> {
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let store = app.store.lock().unwrap();
        home::view(&store, &app.sources, now(), app.fetching.load(Ordering::SeqCst))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| format!("{error:#}"))
}

/// Runs a piece of work on the database off the interface's thread.
async fn with_store<T: Send + 'static>(
    app: &Arc<App>,
    work: impl FnOnce(&Store, &SourceList) -> Result<T> + Send + 'static,
) -> Result<T, String> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || work(&app.store.lock().unwrap(), &app.sources))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
async fn search(app: tauri::State<'_, Arc<App>>, query: String) -> Result<Vec<home::StoryView>, String> {
    with_store(app.inner(), move |store, sources| home::search(store, sources, &query, now())).await
}

#[tauri::command]
async fn source_list(app: tauri::State<'_, Arc<App>>) -> Result<Vec<home::SourceView>, String> {
    with_store(app.inner(), |store, sources| home::source_list(store, sources, now())).await
}

/// Puts a Story on the saved list, or takes it off.
#[tauri::command]
async fn set_saved(app: tauri::State<'_, Arc<App>>, story_id: i64, saved: bool) -> Result<(), String> {
    with_store(app.inner(), move |store, _| store.set_saved(story_id, saved.then(now))).await
}

/// Marks a Story read, as when it is opened, or unread.
#[tauri::command]
async fn set_read(app: tauri::State<'_, Arc<App>>, story_id: i64, read: bool) -> Result<(), String> {
    with_store(app.inner(), move |store, _| store.set_read(story_id, read.then(now))).await
}

/// A Story's Briefing as the Story screen shows it.
#[derive(Serialize)]
struct BriefingState {
    briefing: Option<BriefingView>,
    /// What the writer is doing, while it is writing this Story's Briefing.
    writing: Option<String>,
    /// Why the last attempt failed, if it did.
    error: Option<String>,
    /// False for a Story with one Article: there is nothing to compare.
    can_write: bool,
    /// Whether the writer is a model on this computer, which takes minutes.
    on_this_computer: bool,
}

#[tauri::command]
async fn briefing(app: tauri::State<'_, Arc<App>>, story_id: i64) -> Result<BriefingState, String> {
    let (writing, draft) = match app.writing.lock().unwrap().as_ref() {
        Some(writing) if writing.story_id == story_id => (Some(writing.stage.clone()), writing.draft.clone()),
        _ => (None, None),
    };
    let error = app.briefing_errors.lock().unwrap().get(&story_id).cloned();
    with_store(app.inner(), move |store, sources| {
        let article_count = briefing::shown(&store.articles_of_story(story_id)?).len();
        // A Briefing kept in a shape this version cannot read counts as none.
        let kept = store.briefing(story_id)?.and_then(|body| serde_json::from_str::<Briefing>(&body).ok());
        let briefing =
            draft.or(kept).map(|briefing| briefing::view(briefing, article_count, store, sources)).transpose()?;
        let on_this_computer =
            std::env::var(MODEL_OVERRIDE).is_ok() || Settings::load(store)?.writer == WriterChoice::Local;
        Ok(BriefingState { briefing, writing, error, can_write: article_count >= 2, on_this_computer })
    })
    .await
}

/// Starts writing a Story's Briefing and returns at once; the interface
/// hears `briefing-changed` as the writing moves on. A Briefing being
/// written for another Story is dropped at its next step.
#[tauri::command]
async fn write_briefing(handle: AppHandle, app: tauri::State<'_, Arc<App>>, story_id: i64) -> Result<(), String> {
    let app = app.inner().clone();
    let (turn, set_aside) = {
        let mut writing = app.writing.lock().unwrap();
        if writing.as_ref().is_some_and(|writing| writing.story_id == story_id) {
            return Ok(());
        }
        let set_aside = writing.as_ref().map(|writing| writing.story_id);
        *writing = Some(Writing { story_id, stage: "Fetching the Articles".to_string(), draft: None });
        (app.writing_turn.fetch_add(1, Ordering::SeqCst) + 1, set_aside)
    };
    app.briefing_errors.lock().unwrap().remove(&story_id);
    let _ = handle.emit(BRIEFING_CHANGED, story_id);
    if let Some(set_aside) = set_aside {
        // The Story whose Briefing was being written is told it no longer is.
        let _ = handle.emit(BRIEFING_CHANGED, set_aside);
    }

    tauri::async_runtime::spawn(async move {
        let outcome = write_one(&handle, &app, story_id, turn).await;
        // A later request has taken over; what is being written is no longer ours to clear.
        if app.writing_turn.load(Ordering::SeqCst) != turn {
            return;
        }
        *app.writing.lock().unwrap() = None;
        if let Err(error) = outcome {
            app.briefing_errors.lock().unwrap().insert(story_id, format!("{error:#}"));
        }
        let _ = handle.emit(BRIEFING_CHANGED, story_id);
    });
    Ok(())
}

/// Writes one Story's Briefing with the writer chosen in Settings.
async fn write_one(handle: &AppHandle, app: &Arc<App>, story_id: i64, turn: u64) -> Result<()> {
    let settings = with_store(app, |store, _| Settings::load(store)).await.map_err(|error| anyhow!(error))?;
    if let Ok(model) = std::env::var(MODEL_OVERRIDE) {
        return write_with(&Ollama::local(&model)?, handle, app, story_id, turn).await;
    }
    match settings.writer {
        WriterChoice::Local => write_with(&Ollama::local(&settings.local_model)?, handle, app, story_id, turn).await,
        WriterChoice::Paid => {
            let model = anthropic::model(&settings.paid_model).unwrap_or(&anthropic::MODELS[0]);
            // The operating system may stop to ask the user before it gives the key.
            let key = tauri::async_runtime::spawn_blocking(secrets::kept).await??;
            let key = key.context("No API key is kept. Enter one in Settings, then write the Briefing again.")?;
            write_with(&Claude::new(model, key)?, handle, app, story_id, turn).await
        }
    }
}

/// Writes one Story's Briefing and keeps it, unless a later request takes over.
async fn write_with<W: Writer>(
    writer: &W,
    handle: &AppHandle,
    app: &Arc<App>,
    story_id: i64,
    turn: u64,
) -> Result<()> {
    let name = writer.name();

    // Notes are reused only if this writer took them, reading the way it reads now.
    let name = format!("{name}, reading {}", briefing::READING_VERSION);
    let by_writer = name.clone();
    let (candidates, kept, article_count) = with_store(app, move |store, sources| {
        let articles = store.articles_of_story(story_id)?;
        let shown = briefing::shown(&articles);
        let candidates: Vec<(StoredArticle, f32)> = briefing::candidates(&shown, sources)
            .into_iter()
            .map(|(article, nearness)| (article.clone(), nearness))
            .collect();
        let kept: HashMap<i64, StoredNotes> = store
            .notes_of_story(story_id)?
            .into_iter()
            .filter(|notes| notes.writer == by_writer)
            .map(|notes| (notes.article_id, notes))
            .collect();
        Ok((candidates, kept, shown.len()))
    })
    .await
    .map_err(|error| anyhow!(error))?;

    // An Article this writer has already read in full is not fetched again.
    let read_in_full = |id: i64| kept.get(&id).is_some_and(|notes| notes.seen == Seen::Full.as_str());
    let to_fetch: Vec<&StoredArticle> =
        candidates.iter().map(|(article, _)| article).filter(|article| !read_in_full(article.id)).collect();
    let urls: Vec<String> = to_fetch.iter().map(|article| article.url.clone()).collect();
    let pages = reader::read_all(&urls).await;
    let mut texts: HashMap<i64, String> =
        to_fetch.iter().zip(pages).filter_map(|(article, page)| Some((article.id, page?))).collect();
    for (article, _) in &candidates {
        if read_in_full(article.id) {
            texts.insert(article.id, String::new());
        }
    }

    let candidates: Vec<(&StoredArticle, f32)> = candidates.iter().map(|(article, nearness)| (article, *nearness)).collect();
    let mut chosen = briefing::choose(&candidates, &texts, &app.sources);
    let mut known: HashMap<i64, Notes> = HashMap::new();
    for chosen in &mut chosen {
        let Some(notes) = kept.get(&chosen.article.id) else { continue };
        let full = notes.seen == Seen::Full.as_str();
        if (full || notes.seen == chosen.seen.as_str())
            && let Ok(parsed) = serde_json::from_str(&notes.notes)
        {
            known.insert(chosen.article.id, parsed);
            if full {
                chosen.seen = Seen::Full;
            }
        }
    }

    let on = |step: Step<'_>| -> bool {
        if app.writing_turn.load(Ordering::SeqCst) != turn {
            return false;
        }
        let stage = |stage: String| {
            if let Some(writing) = app.writing.lock().unwrap().as_mut() {
                writing.stage = stage;
            }
        };
        match step {
            Step::Reading { number, total } => stage(format!("Reading Article {number} of {total}")),
            Step::Read { article_id, seen, notes } => {
                // Kept in the background: a slow database must not hold the writer up.
                if let Ok(notes) = serde_json::to_string(notes) {
                    let notes = StoredNotes { article_id, writer: name.clone(), seen: seen.as_str().to_string(), notes };
                    let app = app.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        let _ = app.store.lock().unwrap().save_notes(&notes, now());
                    });
                }
                return true;
            }
            Step::WritingOverview => stage("Writing the overview".to_string()),
            Step::Draft(draft) => {
                if let Some(writing) = app.writing.lock().unwrap().as_mut() {
                    writing.draft = Some(draft.clone());
                    writing.stage = "Looking for disputes".to_string();
                }
            }
            Step::FindingDisputes => {}
        }
        let _ = handle.emit(BRIEFING_CHANGED, story_id);
        true
    };

    let written = briefing::write(writer, chosen, &known, article_count, &app.sources, &now, &on).await?;
    let Some(written) = written else { return Ok(()) };
    let body = serde_json::to_string(&written)?;
    with_store(app, move |store, _| store.save_briefing(story_id, written.written_at, &body))
        .await
        .map_err(|error| anyhow!(error))
}

/// A model the paid writer can use, as Settings lists it.
#[derive(Serialize)]
struct PaidModel {
    id: &'static str,
    name: &'static str,
}

/// What the Settings screen shows.
#[derive(Serialize)]
struct SettingsView {
    writer: WriterChoice,
    local_model: String,
    /// The models Ollama has on this computer; `None` when Ollama is not running.
    local_models: Option<Vec<ollama::LocalModel>>,
    paid_model: String,
    paid_models: Vec<PaidModel>,
    paid_key_kept: bool,
    /// Set when the app was started with a model named for it to try, which
    /// then writes every Briefing whatever is chosen here.
    model_override: Option<String>,
}

#[tauri::command]
async fn settings(app: tauri::State<'_, Arc<App>>) -> Result<SettingsView, String> {
    let settings = with_store(app.inner(), |store, _| Settings::load(store)).await?;
    Ok(SettingsView {
        writer: settings.writer,
        local_model: settings.local_model,
        local_models: ollama::models().await.ok(),
        paid_model: settings.paid_model,
        paid_models: anthropic::MODELS.iter().map(|model| PaidModel { id: model.id, name: model.name }).collect(),
        paid_key_kept: settings.paid_key_kept,
        model_override: std::env::var(MODEL_OVERRIDE).ok(),
    })
}

/// Chooses which writer writes Briefings from now on, and each writer's model.
#[tauri::command]
async fn choose_writer(
    app: tauri::State<'_, Arc<App>>,
    writer: WriterChoice,
    local_model: String,
    paid_model: String,
) -> Result<(), String> {
    with_store(app.inner(), move |store, _| settings::choose(store, writer, &local_model, &paid_model)).await
}

/// Keeps the paid writer's API key in this computer's keychain.
#[tauri::command]
async fn keep_paid_key(app: tauri::State<'_, Arc<App>>, key: String) -> Result<(), String> {
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err("Enter the API key first.".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || secrets::keep(&key))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))?;
    with_store(app.inner(), |store, _| settings::set_key_kept(store, true)).await
}

/// Forgets the paid writer's API key. Briefings go back to the local writer.
#[tauri::command]
async fn forget_paid_key(app: tauri::State<'_, Arc<App>>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(secrets::forget)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))?;
    with_store(app.inner(), |store, _| settings::set_key_kept(store, false)).await
}

#[tauri::command]
async fn refresh_now(handle: AppHandle, app: tauri::State<'_, Arc<App>>) -> Result<(), String> {
    refresh_and_announce(handle, app.inner().clone()).await;
    Ok(())
}

fn set_up(handle: &AppHandle) -> Result<()> {
    let data_dir = handle.path().app_data_dir().context("no place to keep the database")?;
    std::fs::create_dir_all(&data_dir)?;
    let model_dir = handle
        .path()
        .resolve("resources/model", BaseDirectory::Resource)
        .context("could not find the grouping model inside the app")?;

    let app = Arc::new(App {
        sources: SourceList::bundled()?,
        local_sources: LocalSources::bundled()?,
        local_fetching: AtomicBool::new(false),
        local_fetched: Mutex::new(local::Fetched::default()),
        store: Mutex::new(Store::open(&data_dir.join("bloodhound.sqlite"))?),
        model: Mutex::new(None),
        model_dir,
        fetching: AtomicBool::new(false),
        writing: Mutex::new(None),
        writing_turn: AtomicU64::new(0),
        briefing_errors: Mutex::new(HashMap::new()),
    });
    handle.manage(app.clone());

    // There is no background process: fetching happens only while the app is open.
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            // The local Sources are few, so their news is on screen long before the main round ends.
            tauri::async_runtime::spawn(refresh_local_and_announce(handle.clone(), app.clone()));
            refresh_and_announce(handle.clone(), app.clone()).await;
            tokio::time::sleep(FETCH_EVERY).await;
        }
    });
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            set_up(app.handle())?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            home,
            refresh_now,
            search,
            source_list,
            set_saved,
            set_read,
            briefing,
            write_briefing,
            settings,
            choose_writer,
            keep_paid_key,
            forget_paid_key,
            local_news,
            suggest_places,
            set_local_place,
            refresh_local_now
        ])
        .run(tauri::generate_context!())
        .expect("error while running Bloodhound");
}
