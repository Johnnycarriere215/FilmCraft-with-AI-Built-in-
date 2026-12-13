//! The Agent panel: terminals inside FilmCraft that run AI agents in the open project's folder.
//! Clicking the header's Agent button opens the panel and starts the Freebuff CLI, so a prompt
//! typed there works on the project's files at once.
//!
//! Every session runs in its own host process (`panels::agent_host`), detached from the window.
//! Closing FilmCraft does not stop an agent, and the next start of the app lists the sessions it
//! left, so the user can watch and keep working from a new window. The panel and its sessions talk
//! through files in the session folder, so nothing breaks when the window goes away.
//!
//! The terminal registers as a canvas while it shows, as the Timeline does: the dock gives the
//! keyboard to the panel a press reached, and the runtime keeps egui's focus only on the window's
//! canvases. Without that, every key the user typed went to the panel's region and the agent, which
//! looked frozen, never saw a byte. A pass may declare more than one canvas (`host_canvas`): each
//! is its own focus stop that keeps Tab, and the first one declared is only the key target while
//! nothing has focus.
//!
//! A project folder the agents start in gets `AGENTS.md` and `CLAUDE.md` when it has none, so both
//! read the desk's rules: work in the project folder, put the final video in the desk's `finished/`.
//!
//! Every Node agent gets a heap limit (`MAX_HEAP_MB`), and a session's log is trimmed, so a modest
//! machine runs several agents and a window closed for a day costs no more than a fresh one. A
//! session that ended more than a day ago is deleted the next time the panel looks, so the list
//! stays short; one that runs now is never touched.
//!
//! The Shell tab runs the user's own shell. fish asks the terminal what it is before it draws its
//! prompt, and the host answers (`agent_host::terminal_replies`), so the prompt appears at once.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::SyncSender;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _};
use egui::{Color32, FontId, Rect, Sense};
use vt100::Parser;

use super::agent_host;
use crate::FilmcraftApp;
use crate::omarchy::{self, Palette};

const FONT_SIZE: f32 = 13.0;
/// Lines a session keeps on screen, so a long agent run does not grow without limit.
const SCROLLBACK: usize = 1000;
/// Sessions open at once, each with its own tab. Far more sessions than this may exist on disk;
/// only the ones opened here take memory. Two agents are all a modest machine runs well.
const MAX_ATTACHED: usize = 8;
/// The Node heap limit of one agent session, in MB.
pub(crate) const MAX_HEAP_MB: u32 = 512;
/// Bytes the panel reads from a log in one frame.
const READ_CHUNK: u64 = 1 << 18;
/// How long the panel waits for a new host to write its pid.
const START_WAIT: Duration = Duration::from_millis(1500);

/// What the panel starts: the Freebuff CLI, the Claude Code CLI, or the user's shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Freebuff,
    Claude,
    Shell,
}

impl Program {
    /// The tab's name.
    fn title(self) -> String {
        match self {
            Self::Freebuff => tl!("Freebuff").to_string(),
            Self::Claude => tl!("Claude").to_string(),
            Self::Shell => tl!("Shell").to_string(),
        }
    }

    /// The name the session folder's `meta` holds.
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Freebuff => "freebuff",
            Self::Claude => "claude",
            Self::Shell => "shell",
        }
    }

    /// The program a `meta` name gives, if it is one.
    pub(crate) fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "freebuff" => Some(Self::Freebuff),
            "claude" => Some(Self::Claude),
            "shell" => Some(Self::Shell),
            _ => None,
        }
    }

    /// The command the session starts, or `None` for the user's shell.
    pub(crate) fn command(self) -> Option<&'static str> {
        match self {
            Self::Freebuff => Some("freebuff"),
            Self::Claude => Some("claude"),
            Self::Shell => None,
        }
    }

    /// Whether the program is a Node CLI, which takes a heap limit.
    pub(crate) fn is_node(self) -> bool {
        !matches!(self, Self::Shell)
    }
}

/// One session the panel found, running now or ended.
#[derive(Clone, Debug)]
struct Info {
    id: String,
    dir: PathBuf,
    meta: agent_host::Meta,
    running: bool,
    exit: Option<i32>,
}

/// A session the panel reads: its log goes into a terminal parser.
struct Attached {
    id: String,
    dir: PathBuf,
    parser: Parser,
    rows: u16,
    cols: u16,
    /// How much of `out.log` the parser has read.
    offset: u64,
    ended: bool,
    /// The thread that writes keys into the session's `in.fifo`.
    writer: Option<SyncSender<Vec<u8>>>,
    /// The terminal takes the keyboard once, when it opens or when its tab is selected.
    focused_once: bool,
    /// Frames spent asking for the keyboard, so a refused request never keeps stealing it.
    focus_tries: u8,
}

/// What the panel knows: the sessions on disk, the ones it reads, and the one on screen.
struct Panel {
    infos: Vec<Info>,
    attached: Vec<Attached>,
    active: Option<String>,
    scanned: Option<Instant>,
    next: u64,
    /// Whether this run has cleaned up the old finished sessions already.
    pruned: bool,
}

fn state() -> &'static Mutex<Panel> {
    static STATE: OnceLock<Mutex<Panel>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(Panel { infos: Vec::new(), attached: Vec::new(), active: None, scanned: None, next: 1, pruned: false }))
}

fn lock() -> std::sync::MutexGuard<'static, Panel> {
    state().lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The desk folder above `dir`: the one with the rules, the CLI and the finished videos, if any.
fn desk_root(dir: &Path) -> Option<PathBuf> {
    let mut probe = Some(dir);
    for _ in 0..6 {
        let at = probe?;
        if at.join("AGENTS.md").is_file() && at.join("bin").join("fc").is_file() && at.join("finished").is_dir() {
            return Some(at.to_path_buf());
        }
        probe = at.parent();
    }
    None
}

/// The home folder, the last choice when there is no desk.
fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// The desk `dir` belongs to: the one above it, else the usual one in the home folder.
fn desk(dir: &Path) -> Option<PathBuf> {
    desk_root(dir).or_else(|| desk_root(&home().join("Filmcraft-Editing")))
}

/// The folder an agent starts in: the open project's folder while it is inside the desk, else the
/// desk itself, so a session never starts in the home folder with no rules around it. `open` is the
/// project file, `home` and `cwd` are where the user keeps the desk and where the app runs.
fn choose_dir(open: Option<&Path>, home: &Path, cwd: &Path) -> PathBuf {
    let open_dir = open.and_then(Path::parent).filter(|dir| dir.is_dir());
    let desk = open_dir
        .and_then(desk_root)
        .or_else(|| desk_root(cwd))
        .or_else(|| desk_root(&home.join("Filmcraft-Editing")));
    match (desk, open_dir) {
        (Some(root), Some(dir)) if dir.starts_with(&root) => dir.to_path_buf(),
        (Some(root), _) => root,
        (None, Some(dir)) => dir.to_path_buf(),
        (None, None) => home.to_path_buf(),
    }
}

/// The rules a project folder's agents read, for the desk `root` above it.
fn context_files(dir: &Path, root: &Path) -> [String; 2] {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let root = root.display();
    let slug = name.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    let mut text = String::new();
    text.push_str(&format!("# {name}\n\nThis is a FilmCraft video project folder, opened from the FilmCraft app.\n\n"));
    text.push_str(&format!("- The desk folder is `{root}`. Read `{root}/AGENTS.md` first: the rules, the paths and the pipeline.\n"));
    text.push_str(&format!("- Edit the video with `{root}/bin/fc` from this folder, or with the `filmcraft` MCP tools. It prints JSON.\n"));
    text.push_str(&format!("- The command list is `{root}/docs/FILMCRAFT_COMMANDS.md`; recipes are in `{root}/docs/RECIPES.md`.\n"));
    text.push_str("- Work in this folder: it holds `project.fcproj` (the edit), `media/` (copies of the sources), `graphics/` (overlays) and `previews/` (stills).\n");
    text.push_str(&format!("- Final videos go in `{root}/finished/`. Name them `{slug}-<what>.mp4`.\n"));
    text.push_str("- Never edit `project.fcproj` by hand. Use `bin/fc` and let it save.\n");
    text.push_str("- Never move or delete the source files.\n");
    [text.clone(), text]
}

/// Writes `AGENTS.md` and `CLAUDE.md` into the project folder `dir` when it has none, so an agent started
/// there knows the folder's rules and where the finished video goes. Never replaces a file the user wrote,
/// and writes nothing into the desk's own folder.
fn ensure_context(dir: &Path) {
    let Some(root) = desk(dir) else { return };
    if dir == root {
        return;
    }
    let [agents, claude] = context_files(dir, &root);
    for (name, text) in [("AGENTS.md", agents), ("CLAUDE.md", claude)] {
        let path = dir.join(name);
        if !path.exists() {
            let _ = std::fs::write(path, text);
        }
    }
}

/// The folder a session starts in for the open app.
fn project_dir(app: &FilmcraftApp) -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| home());
    choose_dir(app.session.path.as_deref().map(Path::new), &home(), &cwd)
}

/// Where `name` is in the PATH string `path`, if it is anywhere in it.
pub(crate) fn which(name: &str, path: &str) -> Option<PathBuf> {
    path.split(':').filter(|dir| !dir.is_empty()).map(|dir| Path::new(dir).join(name)).find(|file| file.is_file())
}

/// A PATH that reaches the Freebuff CLI and a working Node, then the inherited one. A start from a
/// desktop entry or from Finder has a short PATH: the usual places are added first.
pub(crate) fn path_env(dir: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = home.to_string_lossy().into_owned();
        // Node CLIs installed by npm, bun or Homebrew on macOS, and the app's own install folder.
        for at in [format!("{home}/.local/bin"), format!("{home}/.bun/bin"), format!("{home}/.npm-global/bin")] {
            parts.push(at);
        }
        // A workspace's own Node (the system one may be older than the CLI wants).
        let mut probe = Some(dir);
        for _ in 0..5 {
            let Some(at) = probe else { break };
            let candidate = at.join(".tools").join("node").join("bin");
            if candidate.is_dir() {
                parts.push(candidate.to_string_lossy().into_owned());
                break;
            }
            probe = at.parent();
        }
    }
    for at in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        parts.push(at.to_owned());
    }
    if let Some(existing) = std::env::var_os("PATH") {
        parts.push(existing.to_string_lossy().into_owned());
    }
    parts.join(":")
}

/// A terminal size as the parser asks for it (never zero).
fn nz(value: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(value.max(1)).unwrap()
}

/// The folder the session folders live in.
fn sessions_root() -> Option<PathBuf> {
    let root = filmcraft_engine::autosave::default_data_dir()?.join("agent-sessions");
    std::fs::create_dir_all(&root).ok()?;
    Some(root)
}

/// Every session folder under `root`, newest first.
fn scan(root: &Path) -> Vec<Info> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut infos: Vec<Info> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let dir = entry.path();
            let meta = agent_host::Meta::read(&dir)?;
            let id = entry.file_name().to_string_lossy().into_owned();
            Some(Info { id, dir: dir.clone(), running: agent_host::running(&dir), exit: agent_host::status_of(&dir), meta })
        })
        .collect();
    // The newest session is the first tab.
    infos.sort_by(|a, b| b.meta.start.cmp(&a.meta.start).then_with(|| b.id.cmp(&a.id)));
    infos
}

/// How long a finished session folder stays after it ended: a day, then it is cleaned up.
const KEEP_FINISHED: u64 = 24 * 60 * 60;

/// When the session of `info` ended, in unix seconds: the newest of its `status` and its log, else
/// when it started. A folder only the app wrote has the start time as its age.
fn ended_at(info: &Info) -> u64 {
    let newest = [agent_host::files::STATUS, agent_host::files::OUT]
        .into_iter()
        .filter_map(|name| std::fs::metadata(info.dir.join(name)).ok())
        .filter_map(|meta| meta.modified().ok())
        .filter_map(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|since| since.as_secs())
        .max();
    newest.map_or(info.meta.start, |ended| ended.max(info.meta.start))
}

/// Deletes the folders of sessions that ended more than [`KEEP_FINISHED`] before `now` (unix
/// seconds) and returns how many it deleted. A session that runs now, or that has no end recorded
/// (a host that is still starting, or one the user may still want), is kept.
fn prune(root: &Path, now: u64) -> usize {
    let mut removed = 0;
    for info in scan(root) {
        if info.running || info.exit.is_none() || now.saturating_sub(ended_at(&info)) < KEEP_FINISHED {
            continue;
        }
        if std::fs::remove_dir_all(&info.dir).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// The time now, in seconds, for a new session's name and its `meta`.
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Starts a new session of `program` in `dir` and opens it.
fn spawn_session(panel: &mut Panel, root: &Path, dir: &Path, program: Program) -> Result<(), String> {
    if panel.attached.len() >= MAX_ATTACHED {
        return Err(tlf!("The panel shows at most {n} sessions at once; close one first", n = MAX_ATTACHED).into());
    }
    ensure_context(dir);
    let seq = panel.next;
    panel.next = panel.next.saturating_add(1);
    let id = format!("{}-{}-{seq}", now(), std::process::id());
    let folder = root.join(&id);
    std::fs::create_dir_all(&folder).map_err(|error| format!("no session folder: {error}"))?;
    let meta = agent_host::Meta { program, cwd: dir.to_path_buf(), start: now() };
    meta.write(&folder).map_err(|error| format!("the session folder is not writable: {error}"))?;
    let exe = std::env::current_exe().map_err(|error| format!("no path to FilmCraft: {error}"))?;
    let mut command = std::process::Command::new(exe);
    command
        .arg("--agent-host")
        .arg(&folder)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // Its own process group, so the agent keeps running when FilmCraft closes.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    command.spawn().map_err(|error| format!("could not start {}: {error}", program.title()))?;
    // The pid file says the host holds the terminal now.
    let started = Instant::now();
    while agent_host::pid_of(&folder).is_none() {
        if started.elapsed() > START_WAIT {
            return Err(tlf!("{program} did not start in {dir}", program = program.title(), dir = dir.display()).to_string());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let info = Info { id, dir: folder, meta, running: true, exit: None };
    panel.infos.retain(|held| held.id != info.id);
    panel.infos.insert(0, info.clone());
    attach(panel, info);
    Ok(())
}

/// Opens the session `info`: reads its output so far into a terminal, and sends its keys from now on.
fn attach(panel: &mut Panel, info: Info) {
    if panel.attached.iter().any(|held| held.id == info.id) {
        panel.active = Some(info.id);
        focus_first(panel);
        return;
    }
    if panel.attached.len() >= MAX_ATTACHED {
        // The oldest tab gives up its parser; the agent keeps working.
        let oldest = panel.attached.first().map(|held| held.id.clone());
        if let Some(oldest) = oldest {
            panel.attached.retain(|held| held.id != oldest);
        }
    }
    let mut parser = Parser::new(nz(30), nz(120), SCROLLBACK);
    // The tail of a long log: a session left running for hours opens on its last screenfuls.
    let path = info.dir.join(agent_host::files::OUT);
    if let Ok(mut file) = std::fs::File::open(&path) {
        let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        let from = len.saturating_sub(READ_CHUNK);
        if from > 0 {
            use std::io::Seek as _;
            let _ = file.seek(std::io::SeekFrom::Start(from));
        }
        let mut tail = Vec::new();
        let _ = file.read_to_end(&mut tail);
        parser.process(&tail);
        panel.attached.push(Attached {
            id: info.id.clone(),
            dir: info.dir.clone(),
            ended: info.exit.is_some(),
            parser,
            rows: 30,
            cols: 120,
            offset: len,
            writer: info.running.then(|| writer_thread(info.dir.join(agent_host::files::INPUT))),
            focused_once: false,
            focus_tries: 0,
        });
    } else {
        panel.attached.push(Attached {
            id: info.id.clone(),
            dir: info.dir.clone(),
            ended: info.exit.is_some(),
            parser,
            rows: 30,
            cols: 120,
            offset: 0,
            writer: info.running.then(|| writer_thread(info.dir.join(agent_host::files::INPUT))),
            focused_once: false,
            focus_tries: 0,
        });
    }
    panel.active = Some(info.id);
    focus_first(panel);
}

/// The new tab takes the keyboard once.
fn focus_first(panel: &mut Panel) {
    let active = panel.active.clone();
    if let Some(term) = panel.attached.iter_mut().find(|held| Some(&held.id) == active.as_ref()) {
        term.focused_once = false;
        term.focus_tries = 0;
    }
}

/// A thread that writes `bytes` from the panel into the session's `in.fifo`. The UI never waits on
/// the fifo: a session that ended cannot hold a frame.
fn writer_thread(fifo: PathBuf) -> SyncSender<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(256);
    std::thread::spawn(move || {
        let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(&fifo) else { return };
        for bytes in rx {
            use std::io::Write as _;
            if file.write_all(&bytes).is_err() || file.flush().is_err() {
                return;
            }
        }
    });
    tx
}

/// Sends one control line to the session in `dir`.
fn control(dir: &Path, control: agent_host::Control) {
    use std::io::Write as _;
    let path = dir.join(agent_host::files::CONTROL);
    if let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.write_all(format!("{}\n", control.line()).as_bytes());
    }
}

/// Shows the panel, or starts `program` in the open project's folder. A session of the same program
/// that runs now is opened instead of starting a second one.
pub fn start(app: &FilmcraftApp, program: Program) -> Result<(), String> {
    let Some(root) = sessions_root() else {
        return Err(tl!("No data folder for agent sessions").into());
    };
    let dir = project_dir(app);
    let mut panel = lock();
    refresh(&mut panel, &root);
    let same = panel.infos.iter().find(|info| info.running && info.meta.program == program && info.meta.cwd == dir).cloned();
    if let Some(info) = same {
        attach(&mut panel, info);
        return Ok(());
    }
    spawn_session(&mut panel, &root, &dir, program)
}

/// Starts another session of `program`, even when one runs: the "+" buttons.
pub fn spawn_another(app: &FilmcraftApp, program: Program) -> Result<(), String> {
    let Some(root) = sessions_root() else {
        return Err(tl!("No data folder for agent sessions").into());
    };
    let dir = project_dir(app);
    let mut panel = lock();
    refresh(&mut panel, &root);
    spawn_session(&mut panel, &root, &dir, program)
}

/// Rescans the session folders at most once a second, keeping the tabs in step with the disk.
fn refresh(panel: &mut Panel, root: &Path) {
    let stale = panel.scanned.is_none_or(|at| at.elapsed() > Duration::from_secs(1));
    if !stale {
        return;
    }
    panel.scanned = Some(Instant::now());
    // The old finished sessions go once per run, before the tabs are read.
    if !panel.pruned {
        panel.pruned = true;
        prune(root, now());
    }
    let infos = scan(root);
    // A tab the user opened but whose folder went away closes.
    for info in &infos {
        if let Some(term) = panel.attached.iter_mut().find(|held| held.id == info.id) {
            term.ended = info.exit.is_some() || !info.running;
        }
    }
    panel.infos = infos;
}

/// Ends the session `id`, and its agent with it.
fn stop(panel: &mut Panel, id: &str) {
    if let Some(info) = panel.infos.iter().find(|info| info.id == id) {
        control(&info.dir, agent_host::Control::Stop);
    }
    if let Some(term) = panel.attached.iter_mut().find(|held| held.id == id) {
        term.writer = None;
        term.ended = true;
    }
    panel.scanned = None;
}

/// Ends the session `id` and deletes its folder.
fn remove(panel: &mut Panel, id: &str) {
    stop(panel, id);
    if let Some(info) = panel.infos.iter().find(|info| info.id == id) {
        let _ = std::fs::remove_dir_all(&info.dir);
    }
    panel.attached.retain(|held| held.id != id);
    if panel.active.as_deref() == Some(id) {
        panel.active = panel.attached.first().map(|held| held.id.clone());
    }
    panel.infos.retain(|info| info.id != id);
    panel.scanned = None;
}

/// Reads what the session wrote since the panel last looked.
fn read_new(term: &mut Attached) {
    let path = term.dir.join(agent_host::files::OUT);
    let Ok(mut file) = std::fs::File::open(&path) else { return };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if len < term.offset {
        // The host trimmed the log: start the screen again from its tail.
        term.parser = Parser::new(nz(term.rows), nz(term.cols), SCROLLBACK);
        term.offset = len.saturating_sub(READ_CHUNK);
    }
    if len <= term.offset {
        return;
    }
    if len - term.offset > READ_CHUNK {
        term.offset = len - READ_CHUNK;
    }
    use std::io::Seek as _;
    if file.seek(std::io::SeekFrom::Start(term.offset)).is_err() {
        return;
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_ok() {
        term.offset += bytes.len() as u64;
        term.parser.process(&bytes);
    }
}

/// What a click in the toolbar asks for; applied after the toolbar lets go of the panel.
enum Request {
    New(Program),
    Select(String),
    Stop(String),
    Remove(String),
}

/// The panel: a toolbar, the tabs of the sessions, and the terminal below.
pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let mut child = super::padded_body(ui, rect);
    let dir = project_dir(app);
    let palette = omarchy::palette();
    let mut request: Option<Request> = None;
    let mut message: Option<String> = None;
    let root = sessions_root();
    if let Some(root) = &root {
        refresh(&mut lock(), root);
    }
    {
        let panel = lock();
        if !panel.infos.is_empty() {
            // One button per session, newest first. A repeated program adds its number, so the tabs
            // differ; the shown session's tab starts with a dot, as a document tab's does.
            let titles: Vec<(String, String)> = panel
                .infos
                .iter()
                .map(|info| {
                    let number = panel.infos.iter().filter(|other| other.meta.program == info.meta.program).position(|other| other.id == info.id).unwrap_or(0) + 1;
                    let repeats = panel.infos.iter().filter(|other| other.meta.program == info.meta.program).count();
                    let mut title = info.meta.program.title();
                    if repeats > 1 {
                        title = format!("{title} {number}");
                    }
                    if !info.running {
                        title = format!("{title} · {}", tl!("ended"));
                    }
                    (info.id.clone(), title)
                })
                .collect();
            child.horizontal_wrapped(|ui| {
                for (id, title) in &titles {
                    let label = if panel.active.as_deref() == Some(id.as_str()) { format!("● {title}") } else { title.clone() };
                    if Button::new(label).automation_key(format!("agent.session.{id}")).show(ui).clicked() {
                        request = Some(Request::Select(id.clone()));
                    }
                }
            });
        }
    }
    let active = lock().active.clone();
    child.horizontal_wrapped(|ui| {
        for (program, key) in [(Program::Freebuff, "freebuff"), (Program::Claude, "claude"), (Program::Shell, "shell")] {
            if Button::new(format!("+ {}", program.title())).automation_key(format!("agent.start.{key}")).show(ui).clicked() {
                request = Some(Request::New(program));
            }
        }
        if let Some(id) = &active {
            if Button::new(tl!("Stop").to_string()).automation_key("agent.stop").show(ui).clicked() {
                request = Some(Request::Stop(id.clone()));
            }
            if Button::new(tl!("Remove").to_string()).automation_key("agent.remove").show(ui).clicked() {
                request = Some(Request::Remove(id.clone()));
            }
        }
        ui.add_space(8.0);
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string());
        ui.label(egui::RichText::new(name).color(palette.muted).small()).on_hover_text(dir.display().to_string());
    });
    match request {
        Some(Request::New(program)) => {
            if let Err(error) = spawn_another(app, program) {
                message = Some(error);
            }
        }
        Some(Request::Select(id)) => {
            let info = lock().infos.iter().find(|info| info.id == id).cloned();
            if let Some(info) = info {
                attach(&mut lock(), info);
            }
        }
        Some(Request::Stop(id)) => stop(&mut lock(), &id),
        Some(Request::Remove(id)) => remove(&mut lock(), &id),
        None => {}
    }
    if let Some(error) = message {
        app.ui.status = error.into();
    }
    child.separator();
    let area = child.available_rect_before_wrap();
    if area.width() < 20.0 || area.height() < 20.0 {
        return;
    }
    let font = FontId::monospace(FONT_SIZE);
    let probe = child.painter().layout_no_wrap("M".to_owned(), font.clone(), palette.foreground);
    let cell_w = probe.size().x.max(1.0);
    let cell_h = probe.size().y.max(1.0);
    let cols = ((area.width() / cell_w).floor() as i64).clamp(20, 500) as u16;
    let rows = ((area.height() / cell_h).floor() as i64).clamp(5, 200) as u16;

    let response = child.allocate_rect(area, Sense::click());
    // The window's canvas, as the Timeline is: the runtime keeps egui's focus on it after a press, so the
    // keys the user types reach the agent. Tab stays in egui for it, which the agents use for completion.
    crate::framework::host_canvas(child.ctx(), response.id);
    if response.clicked() {
        child.memory_mut(|m| m.request_focus(response.id));
    }
    let focused = response.has_focus();
    let painter = child.painter().with_clip_rect(area);
    painter.rect_filled(area, 0.0, palette.background);

    let mut panel = lock();
    let active = panel.active.clone();
    let alive = panel.infos.iter().any(|info| info.running);
    // The shown session keeps reading; a tab in the background keeps its agent, and its log grows on
    // disk only, so a window with many sessions stays small.
    if let Some(id) = &active {
        if let Some(term) = panel.attached.iter_mut().find(|held| &held.id == id) {
            read_new(term);
            if term.cols != cols || term.rows != rows {
                term.cols = cols;
                term.rows = rows;
                term.parser.set_size(nz(rows), nz(cols));
                control(&term.dir.clone(), agent_host::Control::Resize { rows, cols });
            }
            // The keyboard goes to the terminal on its first frames; the request takes effect on the
            // next frame, so ask again until the terminal has it.
            if !term.focused_once && term.focus_tries < 30 {
                response.request_focus();
                term.focus_tries = term.focus_tries.saturating_add(1);
                if focused {
                    term.focused_once = true;
                }
            }
            // The wheel walks the scrollback.
            if response.hovered() {
                let delta = child.input(|i| i.smooth_scroll_delta.y);
                if delta.abs() > 0.5 {
                    let step = (delta.abs() / 40.0).ceil() as usize;
                    let current = term.parser.screen().scrollback();
                    let next = if delta > 0.0 { (current + step).min(SCROLLBACK) } else { current.saturating_sub(step) };
                    term.parser.screen_mut().set_scrollback(next);
                }
            }
            if focused {
                let events = child.input(|i| i.events.clone());
                let mut bytes = Vec::new();
                for event in events {
                    if let Some(sent) = bytes_for(&event) {
                        bytes.extend_from_slice(&sent);
                    }
                }
                if !bytes.is_empty() {
                    if let Some(writer) = &term.writer {
                        let _ = writer.try_send(bytes);
                    } else {
                        term.ended = true;
                    }
                    term.parser.screen_mut().set_scrollback(0);
                }
            }
            draw(&painter, area, cell_w, cell_h, term, focused, &palette);
        }
    } else {
        // Wrapped to the panel, so a long folder path stays readable.
        let hint = tlf!("Click Freebuff or Claude to start an AI agent in {dir}", dir = dir.display().to_string());
        let galley = painter.layout(hint, FontId::proportional(15.0), palette.muted, (area.width() - 24.0).max(80.0));
        painter.galley(area.center() - galley.size() / 2.0, galley, palette.muted);
    }
    if alive || !panel.attached.is_empty() {
        child.ctx().request_repaint_after(Duration::from_millis(120));
    }
}

fn draw(painter: &egui::Painter, area: Rect, cell_w: f32, cell_h: f32, term: &Attached, focused: bool, palette: &Palette) {
    let screen = term.parser.screen();
    let font = FontId::monospace(FONT_SIZE);
    for row in 0..term.rows {
        // The last cell with a glyph: the blanks after it draw nothing. A blank between two glyphs
        // draws a space, so words keep their spacing.
        let mut last = None;
        for col in 0..term.cols {
            if screen.cell(row, col).is_some_and(|cell| !cell.contents().trim().is_empty()) {
                last = Some(col);
            }
        }
        let Some(last) = last else { continue };
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        job.wrap.max_rows = 1;
        job.break_on_newline = false;
        for col in 0..=last {
            let Some(cell) = screen.cell(row, col) else { continue };
            let contents = cell.contents();
            let text: &str = if contents.is_empty() { " " } else { contents.as_ref() };
            let mut format = egui::TextFormat { font_id: font.clone(), color: palette.foreground, ..Default::default() };
            let mut id = match cell.fgcolor() {
                vt100::Color::Default => 7,
                vt100::Color::Idx(index) => index as u16,
                vt100::Color::Rgb(r, g, b) => {
                    format.color = Color32::from_rgb(r, g, b);
                    u16::MAX
                }
            };
            if cell.bold() && id < 8 {
                id += 8;
            }
            if id != u16::MAX {
                format.color = palette.ansi[id as usize % 16];
            }
            match cell.bgcolor() {
                vt100::Color::Default => {}
                vt100::Color::Idx(index) => format.background = palette.ansi[index as usize % 16],
                vt100::Color::Rgb(r, g, b) => format.background = Color32::from_rgb(r, g, b),
            }
            if cell.inverse() {
                let color = format.color;
                format.color = if matches!(cell.bgcolor(), vt100::Color::Default) { palette.background } else { color };
                format.background = color;
            }
            job.append(text, 0.0, format);
        }
        let galley = painter.layout_job(job);
        let y = area.top() + row as f32 * cell_h;
        painter.galley(egui::pos2(area.left(), y), galley, palette.foreground);
    }
    if focused && !screen.hide_cursor() {
        let (row, col) = screen.cursor_position();
        let at = egui::pos2(area.left() + col as f32 * cell_w, area.top() + row as f32 * cell_h);
        let cursor = Rect::from_min_size(at, egui::vec2(cell_w, cell_h));
        painter.rect_filled(cursor, 0.0, palette.cursor.gamma_multiply(0.7));
    }
}

/// The bytes a key or paste sends to the program.
fn bytes_for(event: &egui::Event) -> Option<Vec<u8>> {
    match event {
        egui::Event::Text(text) => Some(text.clone().into_bytes()),
        egui::Event::Paste(text) => Some(text.clone().into_bytes()),
        egui::Event::Key { key, pressed: true, modifiers, .. } => {
            if modifiers.command && !modifiers.shift && !modifiers.alt {
                if let Some(byte) = ctrl_byte(*key) {
                    return Some(vec![byte]);
                }
            }
            let bytes: &[u8] = match key {
                egui::Key::Enter => b"\r",
                egui::Key::Tab => b"\t",
                egui::Key::Backspace => b"\x7f",
                egui::Key::Escape => b"\x1b",
                egui::Key::ArrowUp => b"\x1b[A",
                egui::Key::ArrowDown => b"\x1b[B",
                egui::Key::ArrowRight => b"\x1b[C",
                egui::Key::ArrowLeft => b"\x1b[D",
                egui::Key::Home => b"\x1b[H",
                egui::Key::End => b"\x1b[F",
                egui::Key::Delete => b"\x1b[3~",
                egui::Key::PageUp => b"\x1b[5~",
                egui::Key::PageDown => b"\x1b[6~",
                _ => return None,
            };
            Some(bytes.to_vec())
        }
        _ => None,
    }
}

/// The control byte of Ctrl+letter.
fn ctrl_byte(key: egui::Key) -> Option<u8> {
    use egui::Key;
    let letter = match key {
        Key::A => b'a',
        Key::B => b'b',
        Key::C => b'c',
        Key::D => b'd',
        Key::E => b'e',
        Key::F => b'f',
        Key::G => b'g',
        Key::H => b'h',
        Key::I => b'i',
        Key::J => b'j',
        Key::K => b'k',
        Key::L => b'l',
        Key::M => b'm',
        Key::N => b'n',
        Key::O => b'o',
        Key::P => b'p',
        Key::Q => b'q',
        Key::R => b'r',
        Key::S => b's',
        Key::T => b't',
        Key::U => b'u',
        Key::V => b'v',
        Key::W => b'w',
        Key::X => b'x',
        Key::Y => b'y',
        Key::Z => b'z',
        _ => return None,
    };
    Some(letter & 0x1f)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A desk with the rules, the CLI and the finished folder, and a project folder under it with no rules.
    fn desk_with_project() -> (tempfile::TempDir, PathBuf) {
        let desk = tempfile::tempdir().unwrap();
        let root = desk.path();
        std::fs::create_dir(root.join("bin")).unwrap();
        std::fs::write(root.join("bin").join("fc"), "#!/bin/sh\n").unwrap();
        std::fs::create_dir(root.join("finished")).unwrap();
        std::fs::write(root.join("AGENTS.md"), "desk rules\n").unwrap();
        let project = root.join("projects").join("agent-test");
        std::fs::create_dir_all(&project).unwrap();
        (desk, project)
    }

    /// The desk root of the fixture above.
    fn root_of(project: &Path) -> PathBuf {
        project.parent().unwrap().parent().unwrap().to_path_buf()
    }

    /// An open project inside the desk runs in the project's folder.
    #[test]
    fn a_project_inside_the_desk_starts_in_the_project_folder() {
        let (_desk, project) = desk_with_project();
        let home = tempfile::tempdir().unwrap();
        let file = project.join("project.fcproj");
        std::fs::write(&file, "{}").unwrap();
        assert_eq!(choose_dir(Some(&file), home.path(), home.path()), project, "the open project's folder");
    }

    /// A project outside the desk, and no open project at all, start at the desk: never in the home folder.
    #[test]
    fn an_open_project_outside_the_desk_starts_at_the_desk() {
        let (desk, _project) = desk_with_project();
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("Filmcraft-Editing").join("bin")).unwrap();
        std::fs::write(home.path().join("Filmcraft-Editing").join("bin").join("fc"), "#!/bin/sh\n").unwrap();
        std::fs::create_dir(home.path().join("Filmcraft-Editing").join("finished")).unwrap();
        std::fs::write(home.path().join("Filmcraft-Editing").join("AGENTS.md"), "desk rules\n").unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let file = elsewhere.path().join("project.fcproj");
        std::fs::write(&file, "{}").unwrap();
        assert_eq!(choose_dir(Some(&file), home.path(), home.path()), home.path().join("Filmcraft-Editing"), "the desk in the home folder");
        assert_eq!(choose_dir(None, home.path(), home.path()), home.path().join("Filmcraft-Editing"), "no open project: the desk");
        assert_eq!(choose_dir(None, home.path(), &desk.path().join("projects")), desk.path(), "the desk the app runs in wins");
    }

    /// With no desk anywhere the panel stays where the work is: the project's folder, else the home folder.
    #[test]
    fn without_a_desk_the_panel_stays_where_the_work_is() {
        let empty = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let file = project.path().join("project.fcproj");
        std::fs::write(&file, "{}").unwrap();
        assert_eq!(choose_dir(Some(&file), home.path(), empty.path()), project.path(), "the open project's folder");
        assert_eq!(choose_dir(None, home.path(), empty.path()), home.path(), "the home folder");
    }

    /// A project folder with no rules gets both files when an agent starts there, and both say to work in
    /// the folder and to put the final video in the desk's `finished/`.
    #[test]
    fn a_project_folder_with_no_rules_gets_both_files() {
        let (_desk, project) = desk_with_project();
        let root = root_of(&project);

        ensure_context(&project);

        assert_eq!(desk(&project).as_deref(), Some(root.as_path()), "the desk above the project is found");
        let agents = std::fs::read_to_string(project.join("AGENTS.md")).expect("AGENTS.md was written");
        let claude = std::fs::read_to_string(project.join("CLAUDE.md")).expect("CLAUDE.md was written");
        assert_eq!(agents, claude, "both files say the same thing");
        for text in [&agents, &claude] {
            assert!(text.contains("This is a FilmCraft video project folder"), "{text}");
            assert!(text.contains("Work in this folder:"), "where the work goes: {text}");
            assert!(text.contains(&format!("`{}/bin/fc`", root.display())), "the CLI to work with: {text}");
            assert!(text.contains(&format!("`{}/finished/`", root.display())), "where the final video goes: {text}");
            assert!(text.contains("`agent-test-<what>.mp4`"), "the final name: {text}");
        }
        assert!(!root.join("CLAUDE.md").exists(), "the desk's own folder is left alone");
    }

    /// A file the user wrote stays as it is.
    #[test]
    fn an_existing_rules_file_is_kept() {
        let (_desk, project) = desk_with_project();
        std::fs::write(project.join("AGENTS.md"), "my own rules\n").unwrap();

        ensure_context(&project);

        assert_eq!(std::fs::read_to_string(project.join("AGENTS.md")).unwrap(), "my own rules\n");
        assert!(project.join("CLAUDE.md").exists(), "the other file is still written");
    }

    /// Starts a session folder in `root` and returns it. `end` is when it ended, as the time of its
    /// `status` file; `None` leaves the session without one, and `alive` says whether it runs now.
    fn session(root: &Path, id: &str, start: u64, end: Option<u64>, alive: bool) -> PathBuf {
        let folder = root.join(id);
        std::fs::create_dir(&folder).unwrap();
        agent_host::Meta { program: Program::Freebuff, cwd: folder.clone(), start }.write(&folder).unwrap();
        let pid = if alive { std::process::id() } else { 4_294_967_294 };
        std::fs::write(folder.join(agent_host::files::PID), pid.to_string()).unwrap();
        if let Some(end) = end {
            let status = folder.join(agent_host::files::STATUS);
            std::fs::write(&status, format!("exited 0\n")).unwrap();
            // The status goes last: its time is when the session ended.
            std::fs::File::options().write(true).open(&status).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(end)).unwrap();
        }
        folder
    }

    /// A session that ended more than a day ago is deleted when the panel first looks; a running one,
    /// a fresh one and one with no end recorded stay.
    #[test]
    fn old_finished_sessions_are_deleted_and_running_ones_are_not() {
        let root = tempfile::tempdir().unwrap();
        let now = 1_800_000_000;
        let day = KEEP_FINISHED;
        let old = session(root.path(), "old", now - 3 * day, Some(now - 2 * day), false);
        let fresh = session(root.path(), "fresh", now - 3600, Some(now - 1800), false);
        let running = session(root.path(), "running", now - 3 * day, None, true);
        let waiting = session(root.path(), "waiting", now - 3 * day, None, false);

        assert_eq!(prune(root.path(), now), 1, "only the old finished session goes");
        assert!(!old.exists(), "the finished session of two days ago is deleted");
        assert!(fresh.exists(), "yesterday's session is kept");
        assert!(running.exists(), "a session that runs now is never deleted");
        assert!(waiting.exists(), "a folder with no end recorded is kept");
    }

    /// Once a run, the panel cleans up before it lists the tabs.
    #[test]
    fn the_panel_cleans_up_once_before_it_lists_the_tabs() {
        let root = tempfile::tempdir().unwrap();
        let old = session(root.path(), "old", 1, Some(2), false);
        let mut panel = Panel { infos: Vec::new(), attached: Vec::new(), active: None, scanned: None, next: 1, pruned: false };

        refresh(&mut panel, root.path());

        assert!(!old.exists(), "the old session is gone from the disk");
        assert!(panel.infos.is_empty(), "and from the tabs");
        assert!(panel.pruned, "the cleanup ran once");
    }

    /// The tabs list every session folder, newest first, running or ended.
    #[test]
    fn the_panel_finds_every_session_folder_again() {
        let root = tempfile::tempdir().unwrap();
        for (id, start, ended) in [("old", 10, true), ("new", 20, false)] {
            let folder = root.path().join(id);
            std::fs::create_dir(&folder).unwrap();
            agent_host::Meta { program: Program::Freebuff, cwd: folder.clone(), start }.write(&folder).unwrap();
            std::fs::write(folder.join(agent_host::files::PID), "4294967294").unwrap();
            if ended {
                std::fs::write(folder.join(agent_host::files::STATUS), "exited 0\n").unwrap();
            }
        }
        std::fs::create_dir(root.path().join("not-a-session")).unwrap();
        let infos = scan(root.path());
        assert_eq!(infos.iter().map(|info| info.id.as_str()).collect::<Vec<_>>(), ["new", "old"], "newest first, a folder with no meta skipped");
        assert!(infos.iter().all(|info| !info.running), "a hard-coded, missing pid is not a running session");
        assert_eq!(infos[1].exit, Some(0));
    }
}
