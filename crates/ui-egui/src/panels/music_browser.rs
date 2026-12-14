//! The music browser: background music for a project, from the Internet Archive (`music-browser`
//! feature, off in every other build). File ▸ Import ▸ Music Browser… opens it.
//!
//! The user types a search, opens an item and adds one of its audio files. Adding downloads the
//! file into the project's `media/` folder (or the data folder's `music/` when the project is not
//! saved), imports it with `mediaBrowser.import`, and places it at the start of the sequence on
//! A1 at −18 dB, as `bin/fc-music` does.
//!
//! Every request runs on a thread of its own (`curl`, then the JSON parse), and the dialog asks for
//! a frame until the answer arrives, so a slow or missing network never holds the window. What an
//! answer brought is kept while the window is open: a repeated search or a second look at an item
//! costs no network. Row labels are built once when an answer arrives, not on every frame. Nothing here
//! runs in a build without the feature: the menu row, the dialog and this module are all behind
//! `#[cfg(feature = "music-browser")]`.
//!
//! The window is one of the app's hosted dialogs, so its title bar, list rows and footer look as
//! production's do, and every text goes through `tl!`/`tlf!` like the rest of the interface.
//!
//! The Internet Archive's search API needs no key: `advancedsearch.php` for the items and
//! `metadata/<id>` for an item's files, which `download/<id>/<file>` serves.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use craft::behavior::{DisplayOrder, ItemSource, Selection, SelectionChange};
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, CollectionEvent, LeadSource, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _};
use craft::ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Row;
use craft::ui::list::{List, ListRow};
use craft::ui::sections::{DialogRole, FooterButton};
use craft::ui::text::TextField;
use serde_json::{Value, json};

use crate::FilmcraftApp;

/// How long `curl` may take for a search or an item's file list.
const FETCH_TIMEOUT: &str = "30";
/// How long `curl` may take for an audio file.
const DOWNLOAD_TIMEOUT: &str = "600";
/// The level the music lands at, in dB, as the desk's `bin/fc-music` sets it.
const MUSIC_DB: f64 = -18.0;

/// One item of the archive: a recording, an album or a collection of tracks.
#[derive(Clone, Debug, PartialEq)]
struct Track {
    identifier: String,
    title: String,
    creator: String,
    downloads: u64,
}

/// One audio file of an item.
#[derive(Clone, Debug, PartialEq)]
struct File {
    name: String,
    format: String,
    bytes: u64,
    seconds: f64,
}

/// What a worker thread sends back to the window.
enum Job {
    /// The tracks of the query that asked, or why the search failed.
    Results(String, Result<Vec<Track>, String>),
    Files(Result<Vec<File>, String>),
    /// The downloaded file, or why the download failed.
    Downloaded(Result<PathBuf, String>),
}

/// What a click in the window asks the app to do.
enum Action {
    Search,
    Open(Track),
    Add(File),
}

/// What the window fetched, kept until it closes: a repeated search or a second look at an item
/// costs no network. A search is keyed by the folded query, an item by its identifier.
#[derive(Default)]
struct Cache {
    searches: HashMap<String, Vec<Track>>,
    files: HashMap<String, Vec<File>>,
}

/// The search key of `query`: the archive does not care about case, so neither does the cache.
fn cache_key(query: &str) -> String {
    query.trim().to_lowercase()
}

/// The dialog and what it last found.
pub(crate) struct MusicBrowserDialog {
    query: String,
    results: Vec<Track>,
    /// The rows of `results`, built when they arrive.
    rows: Vec<String>,
    selection: Selection<usize>,
    /// The item whose files the dialog lists.
    opened: Option<Track>,
    files: Vec<File>,
    /// The rows of `files`, built when they arrive.
    file_rows: Vec<String>,
    file_selection: Selection<usize>,
    /// The worker's answer is on its way.
    busy: bool,
    job: Option<Receiver<Job>>,
    status: String,
    /// What a click this pass asked for; `poll` runs it with the app.
    action: Option<Action>,
    /// The searches and items this session already fetched.
    cache: Cache,
    /// The text of the last search: Return in the field searches when what it commits differs
    /// from this, so a commit of the same text (the field losing focus) searches nothing.
    committed: String,
}

impl MusicBrowserDialog {
    fn new(query: Option<String>) -> Self {
        Self {
            action: query.is_some().then_some(Action::Search),
            query: query.unwrap_or_default(),
            results: Vec::new(),
            rows: Vec::new(),
            selection: Selection::default(),
            opened: None,
            files: Vec::new(),
            file_rows: Vec::new(),
            file_selection: Selection::default(),
            busy: false,
            job: None,
            status: tl!("Type a word and press Search.").to_owned(),
            cache: Cache::default(),
            committed: String::new(),
        }
    }

    /// The answer of the running job, once it is there.
    fn take_answer(&mut self) -> Option<Job> {
        let rx = self.job.as_ref()?;
        match rx.try_recv() {
            Ok(job) => {
                self.job = None;
                self.busy = false;
                Some(job)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                self.busy = false;
                self.status = tl!("The request stopped.").to_owned();
                None
            }
        }
    }
}

/// Rows of ready-made labels, borrowed rather than built: the text of an answer is made once,
/// when it arrives (see `track_label` and `file_label`).
struct Labels<'a>(&'a [String]);

impl DisplayOrder<usize> for Labels<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|label| Cow::Borrowed(label.as_str()))
    }
}

impl ItemSource<usize> for Labels<'_> {}

/// A track's row: its title, then who made it and how many times it was downloaded.
fn track_label(track: &Track) -> String {
    let creator = if track.creator.is_empty() { String::new() } else { format!(" · {}", track.creator) };
    let downloads = if track.downloads > 0 { format!(" · {}", tlf!("{n} downloads", n = track.downloads)) } else { String::new() };
    format!("{}{creator}{downloads}", track.title)
}

/// A file's row: its name and format, then its size and length.
fn file_label(file: &File) -> String {
    let size = if file.bytes > 0 { format!(" · {}", tlf!("{size} MB", size = format!("{:.1}", file.bytes as f64 / 1_048_576.0))) } else { String::new() };
    let length = if file.seconds > 0.0 { format!(" · {}", clock(file.seconds)) } else { String::new() };
    format!("{} · {}{size}{length}", file.name, file.format)
}

/// Runs `change` on the open dialog, if it is open.
fn with_dialog<R>(ctx: &egui::Context, change: impl FnOnce(&mut MusicBrowserDialog) -> R) -> Option<R> {
    super::dialogs::host(ctx).with(|host| host.get_mut::<MusicBrowserDialog>().map(change))
}

/// Opens the dialog (File ▸ Import ▸ Music Browser...) and searches for `query` at once when there
/// is one, as the menu's `params` and the control channel pass it.
pub fn open_with(ctx: &egui::Context, query: Option<&str>) {
    let query = query.map(str::trim).filter(|query| !query.is_empty()).map(str::to_owned);
    let host = super::dialogs::host(ctx);
    let mut raised = false;
    host.with(|host| {
        if let Some(dialog) = host.get_mut::<MusicBrowserDialog>() {
            raised = true;
            if let Some(query) = query.clone() {
                dialog.query = query;
                dialog.action = Some(Action::Search);
            }
        }
    });
    if !raised {
        host.with(|host| host.open(MusicBrowserDialog::new(query)));
    }
}

/// Shows the tracks an answer (or the cache) gave: the status line says how many there are.
fn show_results(dialog: &mut MusicBrowserDialog, tracks: Vec<Track>) {
    dialog.status = match tracks.is_empty() {
        true => tl!("No music found. Try another word.").to_owned(),
        false => tlf!("{n} items. Open one to see its tracks.", n = tracks.len()),
    };
    dialog.rows = tracks.iter().map(track_label).collect();
    dialog.results = tracks;
}

/// Shows the audio files of the item the dialog has open, as `show_results` does.
fn show_files(dialog: &mut MusicBrowserDialog, files: Vec<File>) {
    dialog.status = tlf!("{n} audio files. Click one to add it to the sequence.", n = files.len());
    dialog.file_rows = files.iter().map(file_label).collect();
    dialog.files = files;
}

/// Searches the archive for what the dialog's field holds, on a thread; a query the cache has
/// shows at once.
fn search(ctx: &egui::Context) {
    let Some(query) = with_dialog(ctx, |dialog| dialog.query.trim().to_owned()) else { return };
    if query.is_empty() {
        with_dialog(ctx, |dialog| dialog.status = tl!("Type a word to search for.").to_owned());
        return;
    }
    let cached = with_dialog(ctx, |dialog| dialog.cache.searches.get(&cache_key(&query)).cloned()).flatten();
    if let Some(tracks) = cached {
        with_dialog(ctx, |dialog| {
            dialog.committed = query;
            show_results(dialog, tracks);
        });
        return;
    }
    let asked = query.clone();
    start(ctx, move || Job::Results(asked.clone(), search_results(&asked)));
    with_dialog(ctx, |dialog| {
        dialog.committed = query.clone();
        dialog.results.clear();
        dialog.rows.clear();
        dialog.selection = Selection::default();
        dialog.files.clear();
        dialog.file_rows.clear();
        dialog.file_selection = Selection::default();
        dialog.opened = None;
        dialog.status = tlf!("Searching the archive for “{query}”…", query = query);
    });
}

/// Percent-encodes `text` for a URL (`/` included).
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Percent-encodes a file's path inside an item, keeping its folders.
fn encode_path(path: &str) -> String {
    path.split('/').map(encode).collect::<Vec<_>>().join("/")
}

/// The address that searches the archive's music for `query`: its Music collection holds the
/// recordings, where the whole audio library holds speeches and readings too.
fn search_url(query: &str) -> String {
    search_at(query, "mediatype:(audio) AND collection:(audio_music)")
}

/// The address that searches every audio item, for a word the Music collection does not hold.
fn search_url_any(query: &str) -> String {
    search_at(query, "mediatype:(audio)")
}

fn search_at(query: &str, filter: &str) -> String {
    format!(
        "https://archive.org/advancedsearch.php?q={}&fl%5B%5D=identifier&fl%5B%5D=title&fl%5B%5D=creator&fl%5B%5D=downloads&rows=40&page=1&output=json",
        encode(&format!("({query}) AND {filter}"))
    )
}

/// The tracks `query` finds: the Music collection's, else any audio item's.
fn search_results(query: &str) -> Result<Vec<Track>, String> {
    let music = parse_search(&fetch(&search_url(query), FETCH_TIMEOUT)?)?;
    if !music.is_empty() {
        return Ok(music);
    }
    parse_search(&fetch(&search_url_any(query), FETCH_TIMEOUT)?)
}

/// The address of the item's file list.
fn metadata_url(identifier: &str) -> String {
    format!("https://archive.org/metadata/{}", encode(identifier))
}

/// The address of one file of an item.
fn download_url(identifier: &str, name: &str) -> String {
    format!("https://archive.org/download/{}/{}", encode(identifier), encode_path(name))
}

/// A text field of an archive answer: a string, or the strings of a list (`title` is often a list).
fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim().to_owned()).filter(|text| !text.is_empty()),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().filter_map(text_of).collect();
            (!parts.is_empty()).then(|| parts.join(", "))
        }
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// The tracks in a `advancedsearch.php` answer, best first (the archive sorts by downloads).
fn parse_search(bytes: &[u8]) -> Result<Vec<Track>, String> {
    let value: Value = serde_json::from_slice(bytes).map_err(|error| tlf!("The archive's answer is not readable: {error}", error = error))?;
    let docs = value
        .get("response")
        .and_then(|response| response.get("docs"))
        .and_then(Value::as_array)
        .ok_or_else(|| tl!("The archive's answer has no items.").to_owned())?;
    Ok(docs
        .iter()
        .filter_map(|doc| {
            let identifier = text_of(doc.get("identifier")?)?;
            let title = doc.get("title").and_then(text_of).unwrap_or_else(|| identifier.clone());
            let creator = doc.get("creator").and_then(text_of).unwrap_or_default();
            let downloads = doc.get("downloads").and_then(Value::as_u64).unwrap_or(0);
            Some(Track { identifier, title, creator, downloads })
        })
        .collect())
}

/// Whether a file of an item is music: an audio name and format, and not a picture or a note.
fn is_audio(name: &str, format: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let audio = [".mp3", ".ogg", ".flac", ".m4a", ".wav", ".opus", ".aac"].iter().any(|suffix| lower.ends_with(suffix));
    let kind = format.to_ascii_lowercase();
    audio || kind.contains("mp3") || kind.contains("ogg") || kind.contains("flac")
}

/// Where a format sits in a list: MP3 first, VBR or not, then the other audio.
fn rank(format: &str) -> u8 {
    let format = format.to_ascii_lowercase();
    match () {
        _ if format == "vbr mp3" => 0,
        _ if format == "mp3" => 1,
        _ if format.contains("mp3") => 2,
        _ if format.contains("ogg") => 3,
        _ => 4,
    }
}

/// The length an item's `length` field gives, in seconds: `223.44`, `1:23` or `0:03:22`.
fn seconds(text: &str) -> Option<f64> {
    let text = text.trim();
    if let Ok(value) = text.parse::<f64>() {
        return (value > 0.0).then_some(value);
    }
    let parts: Vec<f64> = text.split(':').map(|part| part.trim().parse::<f64>()).collect::<Result<Vec<_>, _>>().ok()?;
    let total = match parts.as_slice() {
        [minutes, seconds] => minutes * 60.0 + seconds,
        [hours, minutes, seconds] => hours * 3600.0 + minutes * 60.0 + seconds,
        _ => return None,
    };
    (total > 0.0).then_some(total)
}

/// The audio files of an item, best first. An item whose audio is all private plays only on the
/// archive: the site streams it and gives no file to download.
fn parse_files(bytes: &[u8]) -> Result<Vec<File>, String> {
    let value: Value = serde_json::from_slice(bytes).map_err(|error| tlf!("The item's answer is not readable: {error}", error = error))?;
    let files = value.get("files").and_then(Value::as_array).ok_or_else(|| tl!("This item lists no files. It may be removed or private.").to_owned())?;
    let mut out: Vec<File> = Vec::new();
    let mut stream_only = false;
    for file in files {
        let Some(name) = file.get("name").and_then(text_of) else { continue };
        let format = file.get("format").and_then(text_of).unwrap_or_default();
        if !is_audio(&name, &format) {
            continue;
        }
        if file.get("private").and_then(text_of).is_some_and(|private| private == "true") {
            stream_only = true;
            continue;
        }
        out.push(File {
            bytes: file.get("size").and_then(text_of).and_then(|size| size.parse().ok()).unwrap_or(0),
            seconds: file.get("length").and_then(text_of).and_then(|length| seconds(&length)).unwrap_or(0.0),
            name,
            format,
        });
    }
    out.sort_by(|a, b| rank(&a.format).cmp(&rank(&b.format)).then_with(|| a.name.cmp(&b.name)));
    if out.is_empty() {
        return Err(match stream_only {
            true => tl!("This item plays only on the archive: choose another.").to_owned(),
            false => tl!("This item has no audio file this browser can add: choose another.").to_owned(),
        });
    }
    Ok(out)
}

/// `3:43` from a length in seconds.
fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

/// A file name for the project's `media/`: `music-<name>.<ext>`.
fn file_name_for(name: &str) -> String {
    let stem = Path::new(name).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let words: String = stem.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let clean = words.split('-').filter(|word| !word.is_empty()).collect::<Vec<_>>().join("-");
    let clean = if clean.is_empty() { "track".to_owned() } else { clean };
    let extension = Path::new(name).extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_else(|| "mp3".into());
    format!("music-{clean}.{extension}")
}

/// `path`, or `path-2`, `path-3`… when a file of that name is already there: a second track of the
/// same name never replaces one the project already uses.
fn free_name(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let extension = path.extension().map(|extension| extension.to_string_lossy().into_owned()).unwrap_or_default();
    (2..1000)
        .map(|n| {
            path.with_file_name(match extension.is_empty() {
                true => format!("{stem}-{n}"),
                false => format!("{stem}-{n}.{extension}"),
            })
        })
        .find(|candidate| !candidate.exists())
        .unwrap_or(path)
}

/// `bytes` fetched from `url` with `curl`, which is on Linux and macOS and needs no build setup.
fn fetch(url: &str, timeout: &str) -> Result<Vec<u8>, String> {
    let out = std::process::Command::new("curl")
        .args(["-sS", "-L", "--fail", "--max-time", timeout, "-A", "FilmCraft music browser"])
        .arg(url)
        .output()
        .map_err(|error| tlf!("Could not start curl: {error}", error = error))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(if why.is_empty() { tl!("The archive did not answer.").to_owned() } else { why });
    }
    Ok(out.stdout)
}

/// Downloads `url` into `dest`. The bytes go to `dest.part` and take the name only when the whole
/// file is there, so a download that stops leaves no half track in the project's `media/`.
fn download(url: &str, dest: &Path) -> Result<(), String> {
    let partial = dest.with_extension("part");
    let out = std::process::Command::new("curl")
        .args(["-sS", "-L", "--fail", "--max-time", DOWNLOAD_TIMEOUT, "-A", "FilmCraft music browser", "-o"])
        .arg(&partial)
        .arg(url)
        .output()
        .map_err(|error| tlf!("Could not start curl: {error}", error = error))?;
    let size = std::fs::metadata(&partial).map(|meta| meta.len()).unwrap_or(0);
    if !out.status.success() || size < 1024 {
        let _ = std::fs::remove_file(&partial);
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(match out.status.success() {
            false if !why.is_empty() => why,
            false => tl!("The download did not finish.").to_owned(),
            true => tl!("The download is empty.").to_owned(),
        });
    }
    std::fs::rename(&partial, dest).map_err(|error| tlf!("The download could not take its name: {error}", error = error))
}

/// The folder a downloaded track goes in: the project's `media/`, else the data folder's `music/`.
fn music_dir(app: &FilmcraftApp) -> PathBuf {
    if let Some(folder) = app.session.path.as_deref().and_then(|path| Path::new(path).parent()) {
        return folder.join("media");
    }
    filmcraft_engine::autosave::default_data_dir().unwrap_or_else(std::env::temp_dir).join("music")
}

/// Runs `job` on a thread of its own and asks for frames until its answer arrives.
fn start(ctx: &egui::Context, job: impl FnOnce() -> Job + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(job());
    });
    with_dialog(ctx, |dialog| {
        dialog.job = Some(rx);
        dialog.busy = true;
    });
}

/// Does what a click asked for; a search or a download runs on a thread, an item the cache holds
/// opens at once.
fn run(app: &mut FilmcraftApp, ctx: &egui::Context, action: Action) {
    match action {
        Action::Search => search(ctx),
        Action::Open(track) => {
            let cached = with_dialog(ctx, |dialog| dialog.cache.files.get(&track.identifier).cloned()).flatten();
            if let Some(files) = cached {
                with_dialog(ctx, |dialog| {
                    dialog.opened = Some(track);
                    show_files(dialog, files);
                });
                return;
            }
            let url = metadata_url(&track.identifier);
            start(ctx, move || Job::Files(fetch(&url, FETCH_TIMEOUT).and_then(|bytes| parse_files(&bytes))));
            with_dialog(ctx, |dialog| {
                dialog.files.clear();
                dialog.file_rows.clear();
                dialog.file_selection = Selection::default();
                dialog.status = tlf!("Reading the audio files of “{title}”…", title = track.title);
                dialog.opened = Some(track);
            });
        }
        Action::Add(file) => {
            let Some(track) = with_dialog(ctx, |dialog| dialog.opened.clone()).flatten() else {
                with_dialog(ctx, |dialog| dialog.status = tl!("Open an item first.").to_owned());
                return;
            };
            let dir = music_dir(app);
            let dest = free_name(dir.join(file_name_for(&file.name)));
            if let Err(error) = std::fs::create_dir_all(&dir) {
                with_dialog(ctx, |dialog| dialog.status = tlf!("Could not make {folder}: {error}", folder = dir.display().to_string(), error = error));
                return;
            }
            let url = download_url(&track.identifier, &file.name);
            let to = dest.clone();
            start(ctx, move || Job::Downloaded(download(&url, &to).map(|()| to)));
            with_dialog(ctx, |dialog| dialog.status = tlf!("Downloading {file}…", file = file.name));
        }
    }
}

/// Imports the downloaded `path` into the project and places it on the sequence's first audio
/// track at the music level; the status line says what happened.
fn add_to_project(app: &mut FilmcraftApp, path: &Path) -> String {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let path_text = path.to_string_lossy().into_owned();
    let imported = match app.session.execute("mediaBrowser.import", json!({"paths": [path_text]})) {
        Ok(value) => value,
        Err(error) => {
            return tlf!("Downloaded {name}, but the import failed: {error}", name = name, error = error.to_string());
        }
    };
    let item = imported.get("items").and_then(Value::as_array).and_then(|items| items.first()).and_then(Value::as_u64);
    let Some(item) = item else {
        return tlf!("Downloaded {name}. Add it from the Project panel.", name = name);
    };
    if app.session.active_sequence().is_none() {
        return tlf!("Imported {name}. Open a sequence to place it.", name = name);
    }
    let track = if app.session.active_sequence().is_some_and(|sequence| sequence.audio_tracks.is_empty()) { "new" } else { "A1" };
    let placed = app.session.execute("timeline.place", json!({"item": item, "track": track, "time": 0, "video": false, "audio": true}));
    let Ok(placed) = placed else {
        return tlf!("Imported {name}. Place it from the Project panel.", name = name);
    };
    if let Some(clip) = placed.get("clips").and_then(Value::as_array).and_then(|clips| clips.first()).and_then(Value::as_u64) {
        let _ = app.session.execute("clip.audioGain", json!({"clips": [clip], "mode": "set", "db": MUSIC_DB}));
    }
    app.ui.status = tlf!("Added {name}", name = name);
    tlf!("Added {name} to {track} at {db} dB.", name = name, track = track, db = format!("{MUSIC_DB:.0}"))
}

/// Runs what a click asked for and takes the worker's answer, once each; the dialog is looked up
/// once for the click and once for the answer, not once per step.
pub(crate) fn poll(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let Some((busy, action)) = with_dialog(ctx, |dialog| (dialog.busy, dialog.action.take())) else { return };
    if busy {
        // The answer arrives on its own thread: keep the frames coming while it does.
        ctx.request_repaint_after(Duration::from_millis(150));
    }
    if let Some(action) = action {
        run(app, ctx, action);
    }
    let Some(answer) = with_dialog(ctx, |dialog| dialog.take_answer()).flatten() else { return };
    match answer {
        Job::Results(asked, Ok(tracks)) => {
            with_dialog(ctx, |dialog| {
                dialog.cache.searches.insert(cache_key(&asked), tracks.clone());
                show_results(dialog, tracks);
            });
        }
        Job::Results(_, Err(error)) => {
            with_dialog(ctx, |dialog| dialog.status = error);
        }
        Job::Files(Ok(files)) => {
            with_dialog(ctx, |dialog| {
                if let Some(opened) = &dialog.opened {
                    dialog.cache.files.insert(opened.identifier.clone(), files.clone());
                }
                show_files(dialog, files);
            });
        }
        Job::Files(Err(error)) => {
            // The item has nothing to add: back to the results, with the reason.
            with_dialog(ctx, |dialog| {
                dialog.opened = None;
                dialog.files.clear();
                dialog.file_rows.clear();
                dialog.status = error;
            });
        }
        Job::Downloaded(Ok(path)) => {
            let status = add_to_project(app, &path);
            with_dialog(ctx, |dialog| dialog.status = status);
        }
        Job::Downloaded(Err(error)) => {
            with_dialog(ctx, |dialog| dialog.status = error);
        }
    }
}

impl StackDialog for MusicBrowserDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("musicBrowser")
    }

    fn key(&self) -> Option<&str> {
        Some("musicBrowser")
    }

    fn modeless(&self) -> bool {
        true
    }

    fn show(&mut self, ui: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let mut action: Option<Action> = None;
        let mut back = false;
        let mut opened_item: Option<usize> = None;
        let status = self.status.clone();
        let busy = self.busy;
        let buttons = [FooterButton::new(tl!("Close"), DialogRole::Cancel).key("close")];
        let shown =
            Dialog::new(tl!("Music Browser").to_owned()).automation_key("musicBrowser").modeless().resizable(true).buttons(buttons).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    Text::new(tl!("Search:")).show(ui);
                    // Return in the field searches, as a search box does. The field writes what
                    // is typed as it goes, so the commit alone says nothing: a commit whose text
                    // differs from the last search's is a new one (a commit of the same text is
                    // the field losing focus).
                    let out = TextField::new(tl!("Archive search"), Bind::bound(&mut self.query)).submits().automation_key("musicBrowser.query").show(ui);
                    if out.events.iter().any(|event| matches!(event, craft::behavior::EditEvent::Commit { after, .. } if *after != self.committed)) {
                        action = Some(Action::Search);
                    }
                    if Button::new(tl!("Search")).automation_key("musicBrowser.search").show(ui).clicks > 0 {
                        action = Some(Action::Search);
                    }
                    if busy {
                        ui.spinner();
                    }
                });
                Text::new(status.clone()).shade(Shade::Muted).show(ui);
                if let Some(opened) = &self.opened {
                    Row::new().show(ui, |ui, _| {
                        if Button::new(tl!("← Results")).automation_key("musicBrowser.back").show(ui).clicks > 0 {
                            back = true;
                        }
                        Text::new(format!("{} · {}", opened.title, opened.creator)).show(ui);
                    });
                    let labels = &self.file_rows;
                    let events = List::new(tl!("Audio files"))
                        .select(SelectMode::Single)
                        .selection(Bind::bound(&mut self.file_selection))
                        .max_rows(8)
                        .striped(true)
                        .empty(tl!("No audio file this browser can add."))
                        .show_items(ui, &Labels(labels), &mut |at, _| ListRow::new(labels[*at].clone()).automation_key(format!("musicBrowser.add.{at}")))
                        .events;
                    for event in events {
                        let picked = match event {
                            CollectionEvent::Selection { change: SelectionChange::Set(keys), by: LeadSource::Pointer, .. } => keys.last().copied(),
                            CollectionEvent::Picked { key, .. } | CollectionEvent::Activate(key) => Some(key),
                            _ => None,
                        };
                        if let Some(at) = picked
                            && let Some(file) = self.files.get(at)
                        {
                            action = Some(Action::Add(file.clone()));
                        }
                    }
                    Text::new(tl!("Music from the Internet Archive. Check each item's licence before you publish.")).shade(Shade::Muted).show(ui);
                } else {
                    let labels = &self.rows;
                    let events = List::new(tl!("Items"))
                        .select(SelectMode::Single)
                        .selection(Bind::bound(&mut self.selection))
                        .max_rows(10)
                        .striped(true)
                        .empty(tl!("Search the archive for background music."))
                        .show_items(ui, &Labels(labels), &mut |at, _| ListRow::new(labels[*at].clone()).automation_key(format!("musicBrowser.track.{at}")))
                        .events;
                    for event in events {
                        let picked = match event {
                            CollectionEvent::Selection { change: SelectionChange::Set(keys), by: LeadSource::Pointer, .. } => keys.last().copied(),
                            CollectionEvent::Picked { key, .. } | CollectionEvent::Activate(key) => Some(key),
                            _ => None,
                        };
                        if picked.is_some() {
                            opened_item = picked;
                        }
                    }
                    if let Some(at) = opened_item
                        && let Some(track) = self.results.get(at)
                    {
                        action = Some(Action::Open(track.clone()));
                    }
                }
            });
        if back {
            self.opened = None;
            self.files.clear();
            self.file_rows.clear();
            self.file_selection = Selection::default();
        }
        if let Some(action) = action {
            self.action = Some(action);
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
        shown.output.result(|| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_encoded_and_asks_for_audio() {
        let url = search_url("lo-fi & jazz");
        assert!(url.starts_with("https://archive.org/advancedsearch.php?"), "{url}");
        assert!(url.contains("lo-fi%20%26%20jazz"), "the query is encoded: {url}");
        assert!(url.contains("mediatype%3A%28audio%29"), "only audio: {url}");
        assert!(url.contains("collection%3A%28audio_music%29"), "the Music collection first: {url}");
        assert!(!search_url_any("x").contains("audio_music"), "the wider search is any audio item");
        assert_eq!(encode("a b/c"), "a%20b%2Fc");
        assert_eq!(encode_path("folder/a b.mp3"), "folder/a%20b.mp3");
        assert_eq!(download_url("item 1", "a b.mp3"), "https://archive.org/download/item%201/a%20b.mp3");
        assert_eq!(metadata_url("item"), "https://archive.org/metadata/item");
    }

    #[test]
    fn a_search_answer_gives_its_tracks() {
        let answer = br#"{"response":{"numFound":2,"docs":[
            {"identifier":"one","title":"Quiet Piano","creator":"Ann","downloads":120},
            {"identifier":"two","title":["Two","Titles"],"creator":["Ann","Ben"]},
            {"title":"no identifier"}]}}"#;
        let tracks = parse_search(answer).expect("the answer is read");
        assert_eq!(tracks.len(), 2, "an item with no identifier is skipped");
        assert_eq!(tracks[0], Track { identifier: "one".into(), title: "Quiet Piano".into(), creator: "Ann".into(), downloads: 120 });
        assert_eq!(tracks[1].title, "Two, Titles", "a list of titles is joined");
        assert_eq!(tracks[1].creator, "Ann, Ben");
        assert_eq!(tracks[1].downloads, 0);
        assert!(parse_search(b"not json").unwrap_err().contains("not readable"));
        assert!(parse_search(b"{}").is_err(), "an answer with no items is an error");
    }

    #[test]
    fn an_items_audio_files_are_listed_best_first() {
        let answer = br#"{"files":[
            {"name":"cover.jpg","format":"JPEG","size":"1000"},
            {"name":"notes.txt","format":"Metadata"},
            {"name":"mid.ogg","format":"Ogg Vorbis","size":"900000","length":"1:23"},
            {"name":"best.mp3","format":"VBR MP3","size":"5242880","length":"223.44"},
            {"name":"other.mp3","format":"128Kbps MP3","size":"4000000","length":"0:03:22"},
            {"name":"gone.mp3","format":"VBR MP3","private":"true"}]}"#;
        let files = parse_files(answer).expect("the files are read");
        let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["best.mp3", "other.mp3", "mid.ogg"], "VBR MP3, then MP3, then Ogg; the private file and the pictures are left out");
        assert_eq!(files[0].bytes, 5_242_880);
        assert_eq!(files[0].seconds, 223.44);
        assert_eq!(files[1].seconds, 202.0, "0:03:22 is 202 seconds");
        assert_eq!(files[2].seconds, 83.0);
        assert!(parse_files(br#"{"files":[]}"#).unwrap_err().contains("no audio file"));
        assert!(parse_files(br#"{"files":[{"name":"x.png","format":"PNG"}]}"#).is_err());
        assert!(parse_files(br#"{}"#).is_err(), "an item with no file list is an error");
        // An item whose audio plays only on the archive has no file to download.
        let stream_only = parse_files(br#"{"files":[{"name":"a.mp3","format":"VBR MP3","private":"true"}]}"#).unwrap_err();
        assert!(stream_only.contains("plays only on the archive"), "{stream_only}");
    }

    #[test]
    fn a_length_reads_as_seconds() {
        assert_eq!(seconds("223.44"), Some(223.44));
        assert_eq!(seconds("1:23"), Some(83.0));
        assert_eq!(seconds("0:03:22"), Some(202.0));
        assert_eq!(seconds("0"), None);
        assert_eq!(seconds(""), None);
        assert_eq!(seconds("long"), None);
        assert_eq!(clock(223.4), "3:43");
        assert_eq!(clock(0.0), "0:00");
    }

    #[test]
    fn a_downloaded_name_is_safe_for_the_media_folder() {
        assert_eq!(file_name_for("Best Track (Live).mp3"), "music-best-track-live.mp3");
        assert_eq!(file_name_for("folder/a b.MP3"), "music-a-b.mp3");
        assert_eq!(file_name_for("!!!.ogg"), "music-track.ogg");
        assert_eq!(file_name_for("Folder/A__B  -  C.mp3"), "music-a-b-c.mp3", "runs of separators are one dash");
        assert_eq!(file_name_for("no-extension"), "music-no-extension.mp3");
    }

    /// The bytes go to a `.part` file and take the track's name only when they are all there; a
    /// download that fails leaves nothing in `media/`.
    #[test]
    fn a_download_takes_its_name_only_when_it_is_whole() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("source.mp3");
        std::fs::write(&source, vec![7u8; 4096]).unwrap();
        let dest = folder.path().join("music-a.mp3");
        download(&format!("file://{}", source.display()), &dest).expect("the download lands");
        assert_eq!(std::fs::read(&dest).unwrap().len(), 4096);
        assert!(!dest.with_extension("part").exists(), "the partial file is gone");

        let missing = folder.path().join("music-b.mp3");
        assert!(download("file:///no/such/track.mp3", &missing).is_err());
        assert!(!missing.exists() && !missing.with_extension("part").exists(), "a failed download leaves no file");

        // An empty answer is no track either.
        let empty = folder.path().join("empty.mp3");
        std::fs::write(&empty, b"x").unwrap();
        let target = folder.path().join("music-c.mp3");
        assert!(download(&format!("file://{}", empty.display()), &target).is_err());
        assert!(!target.exists() && !target.with_extension("part").exists());
    }

    /// A second track of the same name takes a new name instead of replacing the first.
    #[test]
    fn a_download_never_replaces_a_track_already_there() {
        let folder = tempfile::tempdir().unwrap();
        let first = folder.path().join("music-a.mp3");
        assert_eq!(free_name(first.clone()), first, "a free name stays as it is");
        std::fs::write(&first, b"one").unwrap();
        let second = free_name(first.clone());
        assert_eq!(second.file_name().unwrap(), "music-a-2.mp3");
        std::fs::write(&second, b"two").unwrap();
        assert_eq!(free_name(first.clone()).file_name().unwrap(), "music-a-3.mp3");
        assert_eq!(std::fs::read(&first).unwrap(), b"one", "the first track is untouched");
    }

    #[test]
    fn a_dialog_says_what_to_do_and_opens_on_a_query() {
        let idle = MusicBrowserDialog::new(None);
        assert_eq!(idle.status, "Type a word and press Search.");
        assert!(idle.action.is_none(), "no query: nothing to search");
        assert_eq!(idle.results.len(), 0);
        let asked = MusicBrowserDialog::new(Some("lofi".into()));
        assert_eq!(asked.query, "lofi");
        assert!(matches!(asked.action, Some(Action::Search)), "a query searches at once");
        assert_eq!(track_label(&Track { identifier: "one".into(), title: "Quiet".into(), creator: "Ann".into(), downloads: 3 }), "Quiet · Ann · 3 downloads");
        assert_eq!(track_label(&Track { identifier: "two".into(), title: "Two".into(), creator: String::new(), downloads: 0 }), "Two");
        assert_eq!(file_label(&File { name: "a.mp3".into(), format: "VBR MP3".into(), bytes: 2_097_152, seconds: 223.44 }), "a.mp3 · VBR MP3 · 2.0 MB · 3:43");
    }

    /// An answer fills the rows once; the list then borrows them, and the cache keeps a search and
    /// an item's files for the session.
    #[test]
    fn an_answer_is_made_into_rows_once_and_kept() {
        let mut dialog = MusicBrowserDialog::new(None);
        show_results(&mut dialog, vec![Track { identifier: "one".into(), title: "Quiet".into(), creator: "Ann".into(), downloads: 3 }]);
        assert_eq!(dialog.rows, ["Quiet · Ann · 3 downloads"]);
        assert_eq!(dialog.status, "1 items. Open one to see its tracks.");
        assert!(matches!(Labels(&dialog.rows).text(0), Some(Cow::Borrowed("Quiet · Ann · 3 downloads"))), "a row is borrowed, not built");
        show_files(&mut dialog, vec![File { name: "a.mp3".into(), format: "VBR MP3".into(), bytes: 2_097_152, seconds: 223.44 }]);
        assert_eq!(dialog.file_rows, ["a.mp3 · VBR MP3 · 2.0 MB · 3:43"]);
        assert_eq!(dialog.status, "1 audio files. Click one to add it to the sequence.");
        assert_eq!(cache_key("  LoFi "), "lofi", "the cache ignores case and spaces");
    }
}
