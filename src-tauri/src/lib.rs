//! Bloodhound's core: fetch feeds, collapse Wire copy, group Articles into
//! Stories, file them under Beats and serve the interface what it draws.

pub mod beats;
pub mod embed;
pub mod feed;
pub mod grouping;
pub mod home;
pub mod pipeline;
pub mod ranking;
pub mod sources;
pub mod store;
pub mod text;
pub mod wire;

use anyhow::{Context, Result};
use beats::{Examples, Filer, FilingRules};
use embed::ModelEmbedder;
use grouping::Rules;
use sources::SourceList;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use store::Store;
use tauri::path::BaseDirectory;
use tauri::{AppHandle, Emitter, Manager};

/// Feeds are fetched at launch and then this often while the app is open.
const FETCH_EVERY: Duration = Duration::from_secs(20 * 60);
/// Told to the interface whenever the home list may have changed.
const HOME_CHANGED: &str = "home-changed";
/// Feeds carry items up to a week old, so Stories that recent are filed.
const FILE_BACK_SECS: i64 = 7 * 24 * 3600;

/// The grouping model, and what it has been told each Beat looks like.
struct Model {
    embedder: ModelEmbedder,
    filer: Filer,
}

struct App {
    sources: SourceList,
    store: Mutex<Store>,
    /// Loaded on first use; it takes a moment.
    model: Mutex<Option<Model>>,
    model_dir: PathBuf,
    fetching: AtomicBool,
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
        store: Mutex::new(Store::open(&data_dir.join("bloodhound.sqlite"))?),
        model: Mutex::new(None),
        model_dir,
        fetching: AtomicBool::new(false),
    });
    handle.manage(app.clone());

    // There is no background process: fetching happens only while the app is open.
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        loop {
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
        .invoke_handler(tauri::generate_handler![home, refresh_now, search, source_list, set_saved, set_read])
        .run(tauri::generate_context!())
        .expect("error while running Bloodhound");
}
