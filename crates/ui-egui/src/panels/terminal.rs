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
//! session that ended more than a day ago is deleted when the app starts, so the list stays short;
//! one that runs now is never touched.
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
/// Bytes the panel reads from a log in one frame. Small enough that eight sessions of a busy agent
/// cost a short step per frame, not a pause.
const READ_CHUNK: u64 = 1 << 16;
/// How many of the newest sessions have their `agent-status.json` read on a scan: the tabs on show,
/// not every session the machine ever ran.
const STATUS_READ: usize = 12;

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
    /// What the agent last reported about the project, from `agent-status.json` in its folder.
    status: Option<ProjectStatus>,
    /// The host says the program stopped taking its keys: the session is alive but stuck.
    waiting: bool,
}

/// What an agent reports about a project (`bin/fc-status`): `working`, `done` or `failed`, the name
/// the agent gave its session, and one line about the work.
#[derive(Clone, Debug)]
struct ProjectStatus {
    state: String,
    /// The session's name, in the agent's words: what the session is doing, not which program runs it.
    title: Option<String>,
    message: String,
}

/// `text`, cut short to fit a tab: at most 40 characters, then an ellipsis.
fn short(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= 40 {
        return text.to_owned();
    }
    let cut: String = text.chars().take(40).collect();
    format!("{}…", cut.trim_end())
}

/// A session's tab: the name the agent gave the session, else the project folder, then the program,
/// the state's mark and the agent's own line about the work. The name it wrote is what tells two
/// sessions of one program apart, so it takes the place of the project folder there.
fn tab_label(info: &Info, program: &str) -> String {
    let subject =
        info.status.as_ref().and_then(|status| status.title.as_deref()).map(str::trim).filter(|title| !title.is_empty()).map(str::to_owned).unwrap_or_else(
            || info.meta.cwd.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| info.meta.cwd.display().to_string()),
        );
    // A session whose program stopped taking keys says so: the user ends it with Force Remove rather
    // than waiting on a terminal that will never answer.
    let mark = if info.running && info.waiting {
        "⚠"
    } else {
        match info.status.as_ref().map(|status| status.state.as_str()) {
            Some("done") => "✓",
            Some("failed") => "✖",
            Some("working") => "●",
            _ => {
                if info.running {
                    "◌"
                } else {
                    "·"
                }
            }
        }
    };
    let ended = match (info.running, info.waiting) {
        (true, true) => " · not responding",
        (true, false) => "",
        _ => " · ended",
    };
    // The agent's own line about the work, kept short so the tab stays one line, and left out when
    // the name it gave already says the same.
    let note = match &info.status {
        Some(status) if !status.message.trim().is_empty() && status.message.trim() != subject => format!(" — {}", short(&status.message)),
        _ => String::new(),
    };
    format!("{mark} {} · {program}{ended}{note}", short(&subject))
}

/// The status an agent wrote into the project folder `cwd`, if it is readable.
fn project_status(cwd: &Path) -> Option<ProjectStatus> {
    let text = std::fs::read_to_string(cwd.join("agent-status.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(ProjectStatus {
        state: value.get("state")?.as_str()?.to_owned(),
        title: value.get("title").and_then(|title| title.as_str()).map(short).filter(|title| !title.is_empty()),
        message: value.get("message").and_then(|message| message.as_str()).unwrap_or("").to_owned(),
    })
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
    /// The thread that writes keys into the session's `in.fifo`; dropped when the session stops.
    writer: Option<SyncSender<Vec<u8>>>,
    /// The thread that writes control lines into the session's `ctl.fifo`.
    control: SyncSender<Vec<u8>>,
    /// The terminal takes the keyboard once, when it opens or when its tab is selected.
    focused_once: bool,
    /// A press landed in the terminal since the last press elsewhere: the keys are for it.
    typing: bool,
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
}

fn state() -> &'static Mutex<Panel> {
    static STATE: OnceLock<Mutex<Panel>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(Panel { infos: Vec::new(), attached: Vec::new(), active: None, scanned: None, next: 1 }))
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
    let desk = open_dir.and_then(desk_root).or_else(|| desk_root(cwd)).or_else(|| desk_root(&home.join("Filmcraft-Editing")));
    match (desk, open_dir) {
        (Some(root), Some(dir)) if dir.starts_with(&root) => dir.to_path_buf(),
        (Some(root), _) => root,
        (None, Some(dir)) => dir.to_path_buf(),
        (None, None) => home.to_path_buf(),
    }
}

/// What the rules say about naming a session (`{root}` is the desk): the panel's tab takes the name
/// the agent writes, so a run names the work and not only the program that does it.
const NAMING: &str = "- Name your session before you start, and keep the name true: write `agent-status.json` in this folder with `{\"state\": \"working\", \"title\": \"<2 to 5 words on what the video is for>\", \"message\": \"<what you are doing now>\"}`; `{root}/bin/fc-status --title` writes the same file. The Agent panel shows the title as this session's tab, so it says what the session does.\n";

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
    text.push_str(&format!(
        "- Mix the sound before you export: `{root}/bin/fc-mix --project {slug} --measure` tags the dialogue, matches it to -16 LUFS, sets the music bed and ducks it. `{root}/docs/AUDIO.md` has the levels and the checks.\n"
    ));
    text.push_str(&format!(
        "- Look at a still (`{root}/bin/fc frame {slug} <seconds>`) and confirm the export with `ffprobe` (length, size, codecs) before you call the video done.\n"
    ));
    text.push_str(
        "- Work in this folder: it holds `project.fcproj` (the edit), `media/` (copies of the sources), `graphics/` (overlays) and `previews/` (stills).\n",
    );
    text.push_str(&NAMING.replace("{root}", &root.to_string()));
    text.push_str(&format!("- Final videos go in `{root}/finished/`. Name them `{slug}-<what>.mp4`.\n"));
    text.push_str("- Never edit `project.fcproj` by hand. Use `bin/fc` and let it save.\n");
    text.push_str("- Never move or delete the source files.\n");
    text.push_str(
        "- To open this project in FilmCraft, save it, then run `file.open` with its absolute path in one call: `{\"id\":\"file.open\",\"params\":{\"path\":\"/abs/path/project.fcproj\"}}`. Send it through the `filmcraft` MCP server (`command_run`) or the CLI on the window's control port. The window shows it at once, with no dialog. `file.open` keeps unsaved changes as a snapshot unless the call passes `\"force\":true`.\n",
    );
    text.push_str(
        "- With no link to the window, open the file with the desktop (`xdg-open` on Linux, `open` on macOS, `start` on Windows): FilmCraft's entry takes a project path. `bin/fc` works headless, so it does not open the window.\n",
    );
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
        // Node CLIs installed by npm, bun, cargo, deno or Homebrew on macOS, and the app's own folder:
        // opencode, codex and the other agents start from here.
        for at in [
            format!("{home}/.local/bin"),
            format!("{home}/.bun/bin"),
            format!("{home}/.npm-global/bin"),
            format!("{home}/.cargo/bin"),
            format!("{home}/.deno/bin"),
        ] {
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
    std::num::NonZeroU16::new(value).unwrap_or(std::num::NonZeroU16::MIN)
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
            Some(Info {
                id,
                dir: dir.clone(),
                running: agent_host::running(&dir),
                exit: agent_host::status_of(&dir),
                waiting: agent_host::waiting(&dir),
                meta,
                status: None,
            })
        })
        .collect();
    // The newest session is the first tab.
    infos.sort_by(|a, b| b.meta.start.cmp(&a.meta.start).then_with(|| b.id.cmp(&a.id)));
    // The agent's report is read for the tabs on show only, once a second, not for the whole history.
    for info in infos.iter_mut().take(STATUS_READ) {
        info.status = project_status(&info.meta.cwd);
    }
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

/// Deletes the finished sessions that ended more than a day ago. The app calls this once at start,
/// so a machine that ran many agents starts clean even when nobody opens the panel.
pub fn prune_sessions() {
    if let Some(root) = sessions_root() {
        prune(&root, now());
    }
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
        return Err(tlf!("The panel shows at most {n} sessions at once; close one first", n = MAX_ATTACHED));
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
    command.arg("--agent-host").arg(&folder).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    // Its own process group, so the agent keeps running when FilmCraft closes.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    command.spawn().map_err(|error| format!("could not start {}: {error}", program.title()))?;
    // The tab shows at once; the host's pid, its log and its end arrive on the next scans, so the
    // frame never waits for a program to start.
    let info = Info { id, dir: folder, meta, running: true, exit: None, status: None, waiting: false };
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
    let mut parser = Parser::new(nz(agent_host::START_ROWS), nz(agent_host::START_COLS), SCROLLBACK);
    let mut offset = 0;
    // The tail of a long log: a session left running for hours opens on its last screenfuls.
    let path = info.dir.join(agent_host::files::OUT);
    if let Ok(mut file) = std::fs::File::open(&path) {
        use std::io::Seek as _;
        offset = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        let _ = file.seek(std::io::SeekFrom::Start(offset.saturating_sub(READ_CHUNK)));
        let mut tail = Vec::new();
        let _ = file.read_to_end(&mut tail);
        parser.process(&tail);
    }
    panel.attached.push(Attached {
        id: info.id.clone(),
        dir: info.dir.clone(),
        parser,
        rows: agent_host::START_ROWS,
        cols: agent_host::START_COLS,
        offset,
        // The writers are always made: a tab shows before its host has made the fifos, and they wait
        // for them, so a session started from the panel takes keys at once.
        writer: Some(fifo_writer(info.dir.join(agent_host::files::INPUT))),
        control: fifo_writer(info.dir.join(agent_host::files::CONTROL)),
        focused_once: false,
        focus_tries: 0,
        typing: false,
    });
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

/// A thread that writes each message into the session's fifo, and returns its queue. The UI never
/// waits on the fifo: a session that ended cannot hold a frame, so a full queue drops the message.
/// Opening a fifo waits for a reader, and the fifo of a session the panel just started appears a
/// moment after its tab, so a message waits here until it can be written.
fn fifo_writer(fifo: PathBuf) -> SyncSender<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(256);
    std::thread::spawn(move || {
        use std::io::Write as _;
        let mut file: Option<std::fs::File> = None;
        for bytes in rx {
            loop {
                if file.is_none() {
                    file = std::fs::OpenOptions::new().write(true).open(&fifo).ok();
                    if file.is_none() {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                }
                let Some(handle) = file.as_mut() else { continue };
                if handle.write_all(&bytes).is_ok() && handle.flush().is_ok() {
                    break;
                }
                // The session's reader went away: open the fifo again for the next message.
                file = None;
            }
        }
    });
    tx
}

/// Sends one control line through the session's own writer, and never waits on the fifo.
fn send_control(term: &Attached, control: agent_host::Control) {
    let _ = term.control.try_send(format!("{}\n", control.line()).into_bytes());
}

/// Sends one control line to the session in `dir` from a thread of its own: for a session the panel
/// lists but does not show, so it has no writer. A session that ended gives no reader, and the
/// thread ends then without holding anything the frame needs.
fn control_line(dir: &Path, control: agent_host::Control) {
    let tx = fifo_writer(dir.join(agent_host::files::CONTROL));
    let _ = tx.send(format!("{}\n", control.line()).into_bytes());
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
    panel.infos = scan(root);
}

/// Ends the session `id`, and its agent with it.
fn stop(panel: &mut Panel, id: &str) {
    match panel.attached.iter_mut().find(|held| held.id == id) {
        Some(term) => {
            send_control(term, agent_host::Control::Stop);
            term.writer = None;
        }
        None => {
            if let Some(info) = panel.infos.iter().find(|info| info.id == id) {
                control_line(&info.dir, agent_host::Control::Stop);
            }
        }
    }
    panel.scanned = None;
}

/// Ends the session `id` and deletes its folder.
fn remove(panel: &mut Panel, id: &str) {
    stop(panel, id);
    if let Some(info) = panel.infos.iter().find(|info| info.id == id) {
        // The folder goes on a thread: a slow disk must not hold the frame.
        let dir = info.dir.clone();
        std::thread::spawn(move || {
            let _ = std::fs::remove_dir_all(dir);
        });
    }
    panel.attached.retain(|held| held.id != id);
    if panel.active.as_deref() == Some(id) {
        panel.active = panel.attached.first().map(|held| held.id.clone());
    }
    panel.infos.retain(|info| info.id != id);
    panel.scanned = None;
}

/// Ends the session `id` at once, even when its program stopped answering its keys, and deletes its
/// folder. The kill goes to the host's process group, so the agent ends with it.
fn force_remove(panel: &mut Panel, id: &str) {
    if let Some(info) = panel.infos.iter().find(|info| info.id == id) {
        agent_host::kill(&info.dir);
        // The folder goes on a thread: a slow disk must not hold the frame.
        let dir = info.dir.clone();
        std::thread::spawn(move || {
            let _ = std::fs::remove_dir_all(dir);
        });
    }
    panel.attached.retain(|held| held.id != id);
    if panel.active.as_deref() == Some(id) {
        panel.active = panel.attached.first().map(|held| held.id.clone());
    }
    panel.infos.retain(|info| info.id != id);
    panel.scanned = None;
}

/// Reads what the session wrote since the panel last looked; whether it read any new output.
fn read_new(term: &mut Attached) -> bool {
    let path = term.dir.join(agent_host::files::OUT);
    let Ok(mut file) = std::fs::File::open(&path) else { return false };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if len < term.offset {
        // The host trimmed the log: start the screen again from its tail.
        term.parser = Parser::new(nz(term.rows), nz(term.cols), SCROLLBACK);
        term.offset = len.saturating_sub(READ_CHUNK);
    }
    if len <= term.offset {
        return false;
    }
    if len - term.offset > READ_CHUNK {
        term.offset = len - READ_CHUNK;
    }
    use std::io::Seek as _;
    if file.seek(std::io::SeekFrom::Start(term.offset)).is_err() {
        return false;
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_ok() {
        term.offset += bytes.len() as u64;
        term.parser.process(&bytes);
        return !bytes.is_empty();
    }
    false
}

/// What a click in the toolbar asks for; applied after the toolbar lets go of the panel.
enum Request {
    New(Program),
    Select(String),
    Stop(String),
    Remove(String),
    /// End the session even when its program stopped answering.
    Force(String),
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
            child.label(egui::RichText::new(tl!("Projects being worked on")).small().color(palette.muted));
            // One tab per session, newest first. Each names the project folder and the agent, with the
            // mark the agent reported: ● working, ✓ done, ✖ failed. A repeated program adds a number.
            let tabs: Vec<(String, String)> = panel
                .infos
                .iter()
                .map(|info| {
                    let number =
                        panel.infos.iter().filter(|other| other.meta.program == info.meta.program).position(|other| other.id == info.id).unwrap_or(0) + 1;
                    let repeats = panel.infos.iter().filter(|other| other.meta.program == info.meta.program).count();
                    let program = if repeats > 1 { format!("{} {number}", info.meta.program.title()) } else { info.meta.program.title() };
                    (info.id.clone(), tab_label(info, &program))
                })
                .collect();
            child.horizontal_wrapped(|ui| {
                for (id, title) in &tabs {
                    let label = if panel.active.as_deref() == Some(id.as_str()) { format!("▸ {title}") } else { title.clone() };
                    if Button::new(label).automation_key(format!("agent.session.{id}")).show(ui).clicked() {
                        request = Some(Request::Select(id.clone()));
                    }
                }
            });
        }
    }
    let active = lock().active.clone();
    child.horizontal(|ui| {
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
            // A session that stopped answering: this ends it at once, whatever state its program is in.
            if Button::new(tl!("Force Remove").to_string()).automation_key("agent.forceRemove").show(ui).clicked() {
                request = Some(Request::Force(id.clone()));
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
        Some(Request::Force(id)) => force_remove(&mut lock(), &id),
        None => {}
    }
    if let Some(error) = message {
        app.ui.status = error;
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
    // The window's canvas, as the Timeline is: the runtime keeps egui's focus on the panel a press reached,
    // so the keys the user types reach the agent. Tab stays in egui for it, which the agents use for
    // completion. The scope is the panel body's own id, the one the dock hands presses to.
    let canvas = child.scope_id();
    crate::framework::host_canvas(child.ctx(), canvas);
    // A press inside the terminal is the terminal's: egui takes its keys from the press on, and it keeps
    // them until the user presses elsewhere. The press point is read from its origin, or the pointer on a
    // press and release that arrive in one pass.
    let pressed = child.input(|i| i.pointer.any_pressed().then(|| i.pointer.press_origin().or_else(|| i.pointer.interact_pos())).flatten());
    if pressed.is_some_and(|at| area.contains(at)) {
        child.memory_mut(|memory| {
            memory.request_focus(response.id);
            memory.set_focus_surrender(response.id, egui::SurrenderFocusOn::Never);
        });
    }
    // The dock marks the panel a press reached as focused; egui's own focus may sit on the view's canvas,
    // so the keys belong to the terminal when either says it is the one the user works in.
    let mut focused = response.has_focus() || child.memory(|memory| memory.has_focus(canvas)) || app.ui.focused == crate::dock::PanelKind::Terminal;
    let painter = child.painter().with_clip_rect(area);
    painter.rect_filled(area, 0.0, palette.background);

    let mut panel = lock();
    let active = panel.active.clone();
    let alive = panel.infos.iter().any(|info| info.running);
    let mut changed = false;
    // The shown session keeps reading; a tab in the background keeps its agent, and its log grows on
    // disk only, so a window with many sessions stays small.
    if let Some(id) = &active {
        if let Some(term) = panel.attached.iter_mut().find(|held| &held.id == id) {
            // A press inside the terminal gives it the keys; a press anywhere else takes them back,
            // whatever the window's focus does with the view's canvas.
            if let Some(at) = pressed {
                term.typing = area.contains(at);
            }
            if term.typing {
                focused = true;
            }
            changed |= read_new(term);
            if term.cols != cols || term.rows != rows {
                term.cols = cols;
                term.rows = rows;
                term.parser.set_size(nz(rows), nz(cols));
                send_control(term, agent_host::Control::Resize { rows, cols });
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
        // New output needs a quick frame; a quiet session needs few, so an idle panel costs little.
        let wait = if changed { 120 } else { 400 };
        child.ctx().request_repaint_after(Duration::from_millis(wait));
    }
}

fn draw(painter: &egui::Painter, area: Rect, cell_w: f32, cell_h: f32, term: &Attached, focused: bool, palette: &Palette) {
    let screen = term.parser.screen();
    let font = FontId::monospace(FONT_SIZE);
    for row in 0..term.rows {
        // The last cell with a glyph: the blanks after it draw nothing. A blank between two glyphs
        // draws a space, so words keep their spacing.
        let last = (0..term.cols).rev().find(|col| screen.cell(row, *col).is_some_and(|cell| !cell.contents().trim().is_empty()));
        let Some(last) = last else { continue };
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        job.wrap.max_rows = 1;
        job.break_on_newline = false;
        // Cells of one colour and weight are one run, so a frame lays out a few pieces a row and not
        // a piece a cell: a wide panel stays light on a small machine.
        let mut run = String::new();
        let mut run_format: Option<egui::TextFormat> = None;
        for col in 0..=last {
            let Some(cell) = screen.cell(row, col) else { continue };
            let contents = cell.contents();
            let text: &str = if contents.is_empty() { " " } else { contents };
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
            if run_format.as_ref() != Some(&format)
                && let Some(previous) = run_format.replace(format)
            {
                job.append(&run, 0.0, previous);
                run.clear();
            }
            run.push_str(text);
        }
        if let Some(previous) = run_format {
            job.append(&run, 0.0, previous);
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
            if modifiers.command
                && !modifiers.shift
                && !modifiers.alt
                && let Some(byte) = ctrl_byte(*key)
            {
                return Some(vec![byte]);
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
            assert!(text.contains("file.open"), "how to open it in FilmCraft: {text}");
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
            std::fs::write(&status, "exited 0\n").unwrap();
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

    /// A session whose program stopped taking keys stays listed and says so, so the user ends it with
    /// Force Remove instead of waiting on a terminal that will never answer.
    #[test]
    fn a_session_that_stopped_taking_keys_is_listed_as_not_responding() {
        let root = tempfile::tempdir().unwrap();
        let stuck = session(root.path(), "stuck", 10, None, true);
        std::fs::write(stuck.join(agent_host::files::STATE), "waiting\n").unwrap();
        let fine = session(root.path(), "fine", 20, None, true);
        std::fs::write(fine.join(agent_host::files::STATE), "ok\n").unwrap();
        let infos = scan(root.path());
        let waiting = |id: &str| infos.iter().find(|info| info.id == id).unwrap_or_else(|| panic!("{id} is listed")).waiting;
        assert!(waiting("stuck"), "the host says its program stopped taking keys");
        assert!(!waiting("fine"), "a session that answers is not marked");
        assert!(infos.iter().all(|info| info.running), "both sessions run, so both can be ended");
    }

    /// The status an agent writes shows on its project's tab, and a long message is cut short.
    #[test]
    fn a_project_status_reaches_its_tab() {
        let folder = tempfile::tempdir().unwrap();
        assert!(project_status(folder.path()).is_none(), "no file, no status");
        std::fs::write(folder.path().join("agent-status.json"), r#"{"state":"done","message":"finished/a.mp4"}"#).unwrap();
        let status = project_status(folder.path()).unwrap();
        assert_eq!(status.state, "done");
        assert_eq!(status.message, "finished/a.mp4");
        assert_eq!(status.title, None, "a status that names no session keeps the project folder");
        assert_eq!(short("done"), "done");
        assert!(short(&"x".repeat(100)).chars().count() <= 41, "the tab stays one line");
    }

    /// A tab names the work the agent reported, not only the program and the folder: two sessions of
    /// one program on one project then read apart.
    #[test]
    fn a_tab_names_the_work_the_agent_reported() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("wedding");
        std::fs::create_dir(&folder).unwrap();
        let meta = agent_host::Meta { program: Program::Freebuff, cwd: folder, start: 1 };
        let mut info = Info { id: "a".into(), dir: root.path().join("a"), meta, running: true, exit: None, status: None, waiting: false };
        assert_eq!(tab_label(&info, "Freebuff"), "◌ wedding · Freebuff", "with no name, the project folder");

        info.status = Some(ProjectStatus { state: "working".into(), title: Some("Wedding — rough cut".into()), message: "cutting the first pass".into() });
        assert_eq!(tab_label(&info, "Freebuff"), "● Wedding — rough cut · Freebuff — cutting the first pass", "the name, then what it does now");

        info.status = Some(ProjectStatus { state: "done".into(), title: Some("Wedding — rough cut".into()), message: "Wedding — rough cut".into() });
        assert_eq!(tab_label(&info, "Freebuff"), "✓ Wedding — rough cut · Freebuff", "a name is not said twice");

        info.running = false;
        assert!(tab_label(&info, "Freebuff").ends_with("· Freebuff · ended"), "an ended session says so");
    }

    /// A control line never holds a frame: a fifo with no reader gets a thread of its own, and a
    /// full queue drops the line instead of waiting. A session that ended leaves such a fifo.
    #[test]
    fn a_control_line_never_waits_for_the_session() {
        let folder = tempfile::tempdir().unwrap();
        let fifo = folder.path().join("ctl.fifo");
        let Ok(status) = std::process::Command::new("mkfifo").arg(&fifo).status() else { return };
        if !status.success() {
            return;
        }
        // No reader ever opens the fifo, as for a session whose host ended.
        let tx = fifo_writer(fifo);
        let started = Instant::now();
        for _ in 0..1000 {
            let _ = tx.try_send(b"resize 30 120\n".to_vec());
        }
        assert!(started.elapsed() < Duration::from_secs(1), "the frame never waits for the fifo");
        let dir = folder.path().to_path_buf();
        let started = Instant::now();
        control_line(&dir, agent_host::Control::Stop);
        assert!(started.elapsed() < Duration::from_secs(1), "a stop for a session with no reader returns at once");
    }

    /// A writer made before the session's fifo exists still sends once the fifo appears: a tab shows before
    /// its host has made the fifo, and a writer that gave up then left that session impossible to type into.
    #[test]
    fn a_writer_made_before_the_fifo_sends_when_it_appears() {
        let folder = tempfile::tempdir().unwrap();
        let fifo = folder.path().join("in.fifo");
        let tx = fifo_writer(fifo.clone());
        let Ok(status) = std::process::Command::new("mkfifo").arg(&fifo).status() else { return };
        if !status.success() {
            return;
        }
        let (got_tx, got_rx) = std::sync::mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || {
            use std::io::Read as _;
            if let Ok(mut file) = std::fs::File::open(&path) {
                let mut buf = [0u8; 16];
                if let Ok(count) = file.read(&mut buf) {
                    let _ = got_tx.send(buf[..count].to_vec());
                }
            }
        });
        tx.send(b"hello\r".to_vec()).unwrap();
        assert_eq!(got_rx.recv_timeout(Duration::from_secs(5)).expect("the bytes reach the fifo"), b"hello\r");
    }
}
