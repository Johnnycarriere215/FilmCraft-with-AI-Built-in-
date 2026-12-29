//! The Update button: checks the project's own GitHub releases and installs the newer release
//! with the same one-line installer that installs FilmCraft.
//!
//! The release version in the tag (`v1.0.4`) and the binary version (`0.21.1`) are not the same
//! number, so the installed release is kept in a small stamp file written by the installers
//! (`installed-release` in the app's data folder). Without a stamp the app compares the newest
//! release with its own binary version.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crate::FilmcraftApp;

/// The GitHub repository that publishes FilmCraft releases.
pub(crate) const REPO: &str = "Johnnycarriere215/FilmCraft-with-AI-Built-in-";
/// The stamp file, in the app's data folder, that holds the installed release tag (`v1.0.4`).
const STAMP_FILE: &str = "installed-release";

/// What the Update button and its dialog show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Idle,
    Checking,
    UpToDate { current: String },
    Available { tag: String },
    Installing { tag: String },
    Installed { tag: String },
    /// A check failure (`tag` is `None`) or an install failure (`tag` names the release to retry).
    Failed { message: String, tag: Option<String> },
}

enum Done {
    Checked(Result<Option<Release>, String>),
    Installed(Result<(), String>, String),
    /// The worker thread ended without an answer.
    Stopped,
}

/// The fields of the newest release the button needs.
struct Release {
    tag: String,
}

pub(crate) struct Runtime {
    pub(crate) state: State,
    dialog_open: bool,
    worker: Option<Receiver<Done>>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self { state: State::Idle, dialog_open: false, worker: None }
    }
}

impl Runtime {
    /// Whether a worker thread is running (the app keeps repainting while one is).
    fn busy(&self) -> bool {
        self.worker.is_some()
    }
}

/// What a dialog button does.
#[derive(Clone, Copy)]
enum Act {
    Close,
    Check,
    Update,
    RetryInstall,
    Restart,
}

/// The Update button and Help ▸ Check for Updates call this.
pub(crate) fn open(app: &mut FilmcraftApp) {
    match &app.release_update.state {
        State::Idle | State::UpToDate { .. } | State::Failed { tag: None, .. } => check(app),
        State::Checking | State::Available { .. } | State::Installing { .. } | State::Installed { .. } | State::Failed { tag: Some(_), .. } => {
            app.release_update.dialog_open = true;
        }
    }
}

/// Starts a release check and opens the dialog.
pub(crate) fn check(app: &mut FilmcraftApp) {
    if app.release_update.busy() {
        app.release_update.dialog_open = true;
        return;
    }
    app.release_update.dialog_open = true;
    app.release_update.state = State::Checking;
    let spawned = spawn_worker(app, "filmcraft-update-check", || Done::Checked(check_release()));
    if !spawned {
        app.release_update.state = State::Failed { message: "Couldn't start the update check.".into(), tag: None };
    }
}

/// Downloads and installs `tag` in a worker thread.
fn install(app: &mut FilmcraftApp, tag: &str) {
    if app.release_update.busy() {
        app.release_update.dialog_open = true;
        return;
    }
    app.release_update.dialog_open = true;
    app.release_update.state = State::Installing { tag: tag.to_string() };
    let wanted = tag.to_string();
    let spawned = spawn_worker(app, "filmcraft-update-install", move || {
        let result = run_installer(&wanted).and_then(|()| write_stamp(&wanted));
        Done::Installed(result, wanted)
    });
    if !spawned {
        app.release_update.state = State::Failed { message: "Couldn't start the installer.".into(), tag: Some(tag.to_string()) };
    }
}

fn spawn_worker(app: &mut FilmcraftApp, name: &'static str, job: impl FnOnce() -> Done + Send + 'static) -> bool {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
        let _ = tx.send(job());
    });
    match spawned {
        Ok(_) => {
            app.release_update.worker = Some(rx);
            true
        }
        Err(_) => false,
    }
}

/// Takes the worker's answer when it is ready, and asks for another frame while one runs.
pub(crate) fn tick(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let rt = &mut app.release_update;
    let Some(rx) = &rt.worker else { return };
    let done = match rx.try_recv() {
        Ok(done) => done,
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        Err(TryRecvError::Disconnected) => Done::Stopped,
    };
    rt.worker = None;
    match done {
        Done::Checked(Ok(Some(release))) => rt.state = State::Available { tag: release.tag },
        Done::Checked(Ok(None)) => rt.state = State::UpToDate { current: installed_display() },
        Done::Checked(Err(message)) => rt.state = State::Failed { message, tag: None },
        Done::Installed(Ok(()), tag) => rt.state = State::Installed { tag },
        Done::Installed(Err(message), tag) => rt.state = State::Failed { message, tag: Some(tag) },
        Done::Stopped => match std::mem::replace(&mut rt.state, State::Idle) {
            State::Installing { tag } => rt.state = State::Failed { message: "The update stopped before it finished.".into(), tag: Some(tag) },
            _ => rt.state = State::Failed { message: "The update check stopped before it finished.".into(), tag: None },
        },
    }
    ctx.request_repaint();
}

/// Shows the update dialog while it is open.
pub(crate) fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    if !app.release_update.dialog_open {
        return;
    }
    if matches!(app.release_update.state, State::Idle) {
        app.release_update.dialog_open = false;
        return;
    }
    use craft::ui::contract::Bind;
    use craft::ui::dialog::Prompt;
    use craft::ui::sections::{DialogRole, FooterButton};

    let state = app.release_update.state.clone();
    let dirty = app.session.is_dirty();
    let ctx = ui.ctx().clone();
    let mut still_open = true;
    type Button = (FooterButton, Act);
    let button = |label: String, role: DialogRole, key: &'static str, act: Act| -> Button { (FooterButton::new(label, role).key(key), act) };
    let (title, message, paragraph, buttons): (String, String, Option<String>, Vec<Button>) = match &state {
        State::Idle => return,
        State::Checking => (
            tl!("Checking for updates").to_string(),
            tl!("Looking for a newer FilmCraft release…").to_string(),
            None,
            vec![button(tl!("Hide").to_string(), DialogRole::Cancel, "hide", Act::Close)],
        ),
        State::UpToDate { current } => (
            tl!("FilmCraft is up to date").to_string(),
            tlf!("FilmCraft {current} is the newest release.", current = current.as_str()),
            None,
            vec![
                button(tl!("Check Again").to_string(), DialogRole::Alternative, "check", Act::Check),
                button(tl!("OK").to_string(), DialogRole::Accept, "ok", Act::Close),
            ],
        ),
        State::Available { tag } => (
            tl!("Update available").to_string(),
            tlf!("FilmCraft {tag} is available.", tag = tag.as_str()),
            Some(tl!("FilmCraft downloads and installs the update by itself. Restart FilmCraft after the update to use it.").to_string()),
            vec![
                button(tl!("Later").to_string(), DialogRole::Cancel, "later", Act::Close),
                button(tl!("Update Now").to_string(), DialogRole::Accept, "now", Act::Update),
            ],
        ),
        State::Installing { tag } => (
            tl!("Updating FilmCraft").to_string(),
            tlf!("FilmCraft is downloading and installing {tag}…", tag = tag.as_str()),
            None,
            vec![button(tl!("Hide").to_string(), DialogRole::Cancel, "hide", Act::Close)],
        ),
        State::Installed { tag } if dirty => (
            tl!("Update installed").to_string(),
            tlf!("FilmCraft {tag} is installed. Save your project, then restart FilmCraft to use it.", tag = tag.as_str()),
            None,
            vec![button(tl!("OK").to_string(), DialogRole::Accept, "ok", Act::Close)],
        ),
        State::Installed { tag } => (
            tl!("Update installed").to_string(),
            tlf!("FilmCraft {tag} is installed. Restart FilmCraft to use it.", tag = tag.as_str()),
            None,
            vec![
                button(tl!("Later").to_string(), DialogRole::Cancel, "later", Act::Close),
                button(tl!("Restart Now").to_string(), DialogRole::Accept, "restart", Act::Restart),
            ],
        ),
        State::Failed { message, tag: Some(_) } => (
            tl!("Couldn't install the update").to_string(),
            message.clone(),
            None,
            vec![
                button(tl!("Close").to_string(), DialogRole::Cancel, "close", Act::Close),
                button(tl!("Try Again").to_string(), DialogRole::Accept, "retry", Act::RetryInstall),
            ],
        ),
        State::Failed { message, tag: None } => (
            tl!("Couldn't check for updates").to_string(),
            message.clone(),
            None,
            vec![
                button(tl!("Close").to_string(), DialogRole::Cancel, "close", Act::Close),
                button(tl!("Check Again").to_string(), DialogRole::Accept, "check", Act::Check),
            ],
        ),
    };
    let answers: Vec<FooterButton> = buttons.iter().map(|(b, _)| b.clone()).collect();
    let mut prompt = Prompt::new(title, message).automation_key("releaseUpdate").opened(Bind::bound(&mut still_open)).answers(answers);
    if let Some(text) = paragraph {
        prompt = prompt.paragraph(text);
    }
    // The same small dialog look the failed-link dialog uses.
    let shown = craft::ui::runtime::env::with_env(ui, crate::panels::dialogs::small_window, |ui| prompt.show(ui));
    let action = shown.picked.and_then(|i| buttons.get(i).map(|(_, act)| *act));
    let closed = shown.closed.is_some() || !still_open;
    match action {
        Some(Act::Close) => app.release_update.dialog_open = false,
        Some(Act::Check) => check(app),
        Some(Act::Update) => {
            if let State::Available { tag } = &state {
                install(app, tag);
            }
        }
        Some(Act::RetryInstall) => {
            if let State::Failed { tag: Some(tag), .. } = &state {
                install(app, tag);
            }
        }
        Some(Act::Restart) => restart(app, &ctx),
        None => {
            if closed {
                app.release_update.dialog_open = false;
            }
        }
    }
}

/// Starts the installed FilmCraft again and closes this copy.
fn restart(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let message = tl!("Couldn't restart FilmCraft. Open it again from your app menu.").to_string();
    let Ok(exe) = std::env::current_exe() else {
        app.ui.status = message;
        return;
    };
    if std::process::Command::new(exe).spawn().is_ok() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    } else {
        app.ui.status = message;
    }
}

/// The HTTP client the release check and the installer download share.
fn http() -> Result<craft::update::Http, String> {
    craft::update::Http::new(concat!("FilmCraft/", env!("CARGO_PKG_VERSION"))).map_err(|e| format!("Couldn't start the connection: {e}"))
}

/// Reads the newest release of [`REPO`] and returns it when it is newer than this copy.
fn check_release() -> Result<Option<Release>, String> {
    let http = http()?;
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
    let json = match http.get_api(&url, None) {
        Ok(craft::update::http::Fetched::Body { text, .. }) => text,
        Ok(craft::update::http::Fetched::RateLimited { .. }) => return Err("GitHub's request limit was reached. Try again later.".into()),
        Ok(craft::update::http::Fetched::NotFound) => return Err("No FilmCraft release was found on GitHub.".into()),
        Ok(craft::update::http::Fetched::NotModified) => return Ok(None),
        Err(e) => return Err(format!("Couldn't reach GitHub: {e}")),
    };
    let latest = craft::update::parse_github_release_list(&json, REPO, false)
        .map_err(|e| format!("Couldn't read the GitHub release list: {e}"))?
        .ok_or("No FilmCraft release was found on GitHub.")?;
    let version = latest.version.clone().ok_or("The newest release has no version number.")?;
    if craft::update::is_newer(&version, &installed_version()) {
        Ok(Some(Release { tag: latest.tag }))
    } else {
        Ok(None)
    }
}

/// Downloads this platform's installer on main and runs it for `tag`, without opening the app.
fn run_installer(tag: &str) -> Result<(), String> {
    let script_name = if cfg!(target_os = "macos") { "install.sh" } else { "install-linux.sh" };
    let url = format!("https://raw.githubusercontent.com/{REPO}/main/{script_name}");
    let http = http()?;
    let script = http.get_text(&url).map_err(|e| format!("Couldn't download the installer: {e}"))?.ok_or("The installer was not found on GitHub.")?;
    if script.trim().is_empty() {
        return Err("The installer on GitHub is empty.".into());
    }
    let path = std::env::temp_dir().join(format!("filmcraft-install-{}.sh", std::process::id()));
    std::fs::write(&path, script).map_err(|e| format!("Couldn't write the installer ({e})"))?;
    let output = std::process::Command::new("sh").arg(&path).env("FILMCRAFT_VERSION", tag).env("FILMCRAFT_NO_OPEN", "1").output();
    let _ = std::fs::remove_file(&path);
    let output = output.map_err(|e| format!("Couldn't start the installer ({e})"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .or_else(|| stdout.lines().rev().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or("The installer stopped with an error.");
    Err(format!("The installer failed: {detail}"))
}

/// The stamp file that holds the installed release tag, in the app's data folder.
fn stamp_path() -> Option<PathBuf> {
    let paths = craft::update::Paths::for_app(&crate::UPDATE_APP).ok()?;
    Some(paths.data.join(STAMP_FILE))
}

/// Reads the installed release tag the installer wrote, when there is one.
fn stamped_tag() -> Option<String> {
    let text = std::fs::read_to_string(stamp_path()?).ok()?;
    let tag = text.trim();
    (!tag.is_empty()).then(|| tag.to_string())
}

/// Writes the installed release tag after a successful self-update.
fn write_stamp(tag: &str) -> Result<(), String> {
    let path = stamp_path().ok_or("Couldn't find the FilmCraft data folder.")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {} ({e})", dir.display()))?;
    }
    std::fs::write(&path, format!("{tag}\n")).map_err(|e| format!("Couldn't write {} ({e})", path.display()))
}

/// The installed version: the stamped release when it is newer than the binary version, else the binary version.
fn installed_version() -> craft::update::Version {
    let binary = craft::update::parse_version(env!("CARGO_PKG_VERSION")).unwrap_or_else(|| craft::update::Version::new(0, 0, 0));
    match stamped_tag().and_then(|tag| craft::update::parse_version(&tag)) {
        Some(stamped) if craft::update::is_newer(&stamped, &binary) => stamped,
        _ => binary,
    }
}

/// The installed release as the dialog shows it.
fn installed_display() -> String {
    stamped_tag().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_version_is_at_least_the_binary_version() {
        let version = installed_version();
        let binary = craft::update::parse_version(env!("CARGO_PKG_VERSION"));
        assert!(binary.is_some(), "the binary version parses");
        if let Some(binary) = binary {
            assert!(!craft::update::is_newer(&binary, &version), "the binary version is not newer than the installed version");
        }
    }
}
