//! The Agent panel: small terminals inside FilmCraft that run AI agents in the open project's
//! folder. Clicking the header's Agent button opens the panel and starts the Freebuff CLI, so a
//! prompt typed there works on the project's files at once.
//!
//! The panel keeps up to [`MAX_SESSIONS`] sessions at the same time, each with its own tab, so
//! Freebuff and Claude can work together while the user edits. A session keeps running while the
//! panel is hidden, and while switched away: switching tabs does not end it. The panel's colours
//! come from the desktop theme.
//!
//! For a 16 GB machine each Node agent gets a heap limit ([`MAX_HEAP_MB`]), so several sessions
//! fit in memory. Ending a session frees its terminal and its agent at once.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _};
use egui::{Color32, FontId, Rect, Sense};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use vt100::Parser;

use crate::FilmcraftApp;
use crate::omarchy::{self, Palette};

const FONT_SIZE: f32 = 13.0;
/// Lines a session keeps, so a long agent run does not grow without limit.
const SCROLLBACK: usize = 2000;
const DEFAULT_COLS: u16 = 120;
const DEFAULT_ROWS: u16 = 30;
/// Sessions at once. Each Node agent takes a few hundred MB; four fit with the app on 16 GB.
const MAX_SESSIONS: usize = 4;
/// The Node heap limit of one agent session, in MB.
const MAX_HEAP_MB: u32 = 768;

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

    /// The command the session starts, or `None` for the user's shell.
    fn command(self) -> Option<&'static str> {
        match self {
            Self::Freebuff => Some("freebuff"),
            Self::Claude => Some("claude"),
            Self::Shell => None,
        }
    }

    /// Whether the program is a Node CLI, which takes a heap limit.
    fn is_node(self) -> bool {
        !matches!(self, Self::Shell)
    }
}

struct Terminal {
    id: u64,
    parser: Parser,
    writer: Box<dyn Write + Send>,
    rx: Receiver<Vec<u8>>,
    child: Box<dyn Child + Send + Sync>,
    master: Box<dyn MasterPty + Send>,
    rows: u16,
    cols: u16,
    dir: PathBuf,
    program: Program,
    ended: bool,
    /// The terminal takes the keyboard once, when it starts or when its tab is selected.
    focused_once: bool,
    /// Frames spent asking for the keyboard, so a refused request never keeps stealing it.
    focus_tries: u8,
}

/// Every session of the panel, and the one on screen.
struct Sessions {
    list: Vec<Terminal>,
    active: usize,
    next: u64,
}

fn state() -> &'static Mutex<Sessions> {
    static STATE: OnceLock<Mutex<Sessions>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(Sessions { list: Vec::new(), active: 0, next: 1 }))
}

fn lock() -> std::sync::MutexGuard<'static, Sessions> {
    state().lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The folder the program runs in: the open project's, else the home folder.
fn project_dir(app: &FilmcraftApp) -> PathBuf {
    if let Some(path) = app.session.path.as_deref() {
        let parent = Path::new(path).parent();
        if let Some(dir) = parent.filter(|d| d.is_dir()) {
            return dir.to_path_buf();
        }
    }
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// A PATH that reaches the Freebuff CLI and a working Node, then the inherited one.
fn path_env(dir: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        parts.push(format!("{}/.local/bin", home.to_string_lossy()));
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
    if let Some(existing) = std::env::var_os("PATH") {
        parts.push(existing.to_string_lossy().into_owned());
    }
    parts.join(":")
}

/// A terminal size as the parser asks for it (never zero).
fn nz(value: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(value.max(1)).unwrap()
}

fn spawn(dir: &Path, program: Program, id: u64) -> Result<Terminal, String> {
    let pty = native_pty_system();
    let pair = pty
        .openpty(PtySize { rows: DEFAULT_ROWS, cols: DEFAULT_COLS, pixel_width: 0, pixel_height: 0 })
        .map_err(|error| format!("no terminal: {error}"))?;
    let mut command = match program.command() {
        Some(name) => CommandBuilder::new(name),
        None => {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "bash".to_owned());
            CommandBuilder::new(shell)
        }
    };
    command.cwd(dir);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("PATH", path_env(dir));
    if program.is_node() {
        // One agent session gets one heap limit, so four of them fit on a 16 GB machine.
        let inherited = std::env::var("NODE_OPTIONS").unwrap_or_default();
        if !inherited.contains("max-old-space-size") {
            let limit = format!("--max-old-space-size={MAX_HEAP_MB}");
            let options = if inherited.trim().is_empty() { limit } else { format!("{inherited} {limit}") };
            command.env("NODE_OPTIONS", options);
        }
    }
    let child = pair.slave.spawn_command(command).map_err(|error| format!("could not start: {error}"))?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|error| format!("no reader: {error}"))?;
    let writer = pair.master.take_writer().map_err(|error| format!("no writer: {error}"))?;
    // Bounded: output a hidden panel did not read yet is dropped, not kept, so a session that runs
    // for hours costs the same memory as a fresh one.
    let (tx, rx): (SyncSender<Vec<u8>>, Receiver<Vec<u8>>) = std::sync::mpsc::sync_channel(512);
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => match tx.try_send(buffer[..n].to_vec()) {
                    Ok(()) | Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Disconnected(_)) => break,
                },
            }
        }
    });
    Ok(Terminal {
        id,
        parser: Parser::new(nz(DEFAULT_ROWS), nz(DEFAULT_COLS), SCROLLBACK),
        writer,
        rx,
        child,
        master: pair.master,
        rows: DEFAULT_ROWS,
        cols: DEFAULT_COLS,
        dir: dir.to_path_buf(),
        program,
        ended: false,
        focused_once: false,
        focus_tries: 0,
    })
}

/// Shows the panel, or starts `program` in the open project's folder. A live session of the same
/// program is selected instead of starting a second one.
pub fn start(app: &FilmcraftApp, program: Program) -> Result<(), String> {
    let mut sessions = lock();
    if let Some(at) = sessions.list.iter().position(|session| session.program == program && !session.ended) {
        sessions.active = at;
        if let Some(session) = sessions.list.get_mut(at) {
            session.focused_once = false;
            session.focus_tries = 0;
        }
        return Ok(());
    }
    open(app, program, &mut sessions)
}

/// Starts a new session of `program`, even when another one runs: the "+" buttons.
pub fn spawn_another(app: &FilmcraftApp, program: Program) -> Result<(), String> {
    let mut sessions = lock();
    open(app, program, &mut sessions)
}

fn open(app: &FilmcraftApp, program: Program, sessions: &mut Sessions) -> Result<(), String> {
    if sessions.list.len() >= MAX_SESSIONS {
        return Err(tlf!("The panel runs at most {n} sessions at once; stop one first", n = MAX_SESSIONS).into());
    }
    let id = sessions.next;
    sessions.next = sessions.next.saturating_add(1);
    let dir = project_dir(app);
    let terminal = spawn(&dir, program, id)?;
    sessions.list.push(terminal);
    sessions.active = sessions.list.len() - 1;
    Ok(())
}

/// Ends session `id`, and its agent with it.
fn stop(sessions: &mut Sessions, id: u64) {
    if let Some(at) = sessions.list.iter().position(|session| session.id == id) {
        if let Some(mut session) = sessions.list.remove(at).into() {
            let _ = session.child.kill();
        }
        if sessions.active >= sessions.list.len() {
            sessions.active = sessions.list.len().saturating_sub(1);
        }
    }
}

/// Ends session `id` and starts the same program again in the same folder.
fn restart(sessions: &mut Sessions, id: u64) {
    let Some(at) = sessions.list.iter().position(|session| session.id == id) else { return };
    let (program, dir) = (sessions.list[at].program, sessions.list[at].dir.clone());
    if let Some(mut old) = sessions.list.remove(at).into() {
        let _ = old.child.kill();
    }
    let next_id = sessions.next;
    sessions.next = sessions.next.saturating_add(1);
    match spawn(&dir, program, next_id) {
        Ok(terminal) => {
            let at = at.min(sessions.list.len());
            sessions.list.insert(at, terminal);
            sessions.active = at;
        }
        Err(_) => {
            if sessions.active >= sessions.list.len() {
                sessions.active = sessions.list.len().saturating_sub(1);
            }
        }
    }
}

/// What a click in the toolbar asks for; applied after the toolbar lets go of the sessions.
enum Request {
    New(Program),
    Select(u64),
    Restart(u64),
    Stop(u64),
}

/// The panel: a toolbar, the tabs of the running sessions, and the terminal below.
pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let mut child = super::padded_body(ui, rect);
    let dir = project_dir(app);
    let palette = omarchy::palette();
    let mut request: Option<Request> = None;
    let active_id: u64;
    let mut message: Option<String> = None;
    {
        let sessions = lock();
        active_id = sessions.list.get(sessions.active).map(|session| session.id).unwrap_or(0);
        if !sessions.list.is_empty() {
            // One button per session; a repeated program adds its number, so the tabs differ. The
            // shown session's tab starts with a dot, as a document tab's does.
            let titles: Vec<(u64, String)> = sessions
                .list
                .iter()
                .map(|session| {
                    let repeats = sessions.list.iter().filter(|other| other.program == session.program).count();
                    let number = sessions.list.iter().filter(|other| other.program == session.program).position(|other| other.id == session.id).unwrap_or(0) + 1;
                    let mut title = session.program.title();
                    if repeats > 1 {
                        title = format!("{title} {number}");
                    }
                    if session.ended {
                        title = format!("{title} · {}", tl!("ended"));
                    }
                    (session.id, title)
                })
                .collect();
            child.horizontal_wrapped(|ui| {
                for (id, title) in &titles {
                    let label = if *id == active_id { format!("● {title}") } else { title.clone() };
                    if Button::new(label).automation_key(format!("agent.session.{id}")).show(ui).clicked() {
                        request = Some(Request::Select(*id));
                    }
                }
            });
        }
        child.horizontal_wrapped(|ui| {
            for (program, key) in [(Program::Freebuff, "freebuff"), (Program::Claude, "claude"), (Program::Shell, "shell")] {
                if Button::new(format!("+ {}", program.title())).automation_key(format!("agent.start.{key}")).show(ui).clicked() {
                    request = Some(Request::New(program));
                }
            }
            if active_id != 0 {
                if Button::new(tl!("Restart").to_string()).automation_key("agent.restart").show(ui).clicked() {
                    request = Some(Request::Restart(active_id));
                }
                if Button::new(tl!("Stop").to_string()).automation_key("agent.stop").show(ui).clicked() {
                    request = Some(Request::Stop(active_id));
                }
            }
            ui.add_space(8.0);
            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string());
            ui.label(egui::RichText::new(name).color(palette.muted).small()).on_hover_text(dir.display().to_string());
        });
    }
    match request {
        Some(Request::New(program)) => {
            if let Err(error) = spawn_another(app, program) {
                message = Some(error);
            }
        }
        Some(Request::Select(id)) => {
            let mut sessions = lock();
            if let Some(at) = sessions.list.iter().position(|session| session.id == id) {
                sessions.active = at;
                if let Some(session) = sessions.list.get_mut(at) {
                    session.focused_once = false;
                    session.focus_tries = 0;
                }
            }
        }
        Some(Request::Restart(id)) => restart(&mut lock(), id),
        Some(Request::Stop(id)) => stop(&mut lock(), id),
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
    if response.clicked() {
        child.memory_mut(|m| m.request_focus(response.id));
    }
    let focused = response.has_focus();
    let painter = child.painter().with_clip_rect(area);
    painter.rect_filled(area, 0.0, palette.background);

    let mut sessions = lock();
    let active = sessions.active;
    // Every session keeps reading, so a tab in the background neither stops its agent nor keeps
    // old output in memory: the parser keeps the last SCROLLBACK lines only.
    for session in sessions.list.iter_mut() {
        while let Ok(bytes) = session.rx.try_recv() {
            session.parser.process(&bytes);
        }
        if !session.ended && matches!(session.child.try_wait(), Ok(Some(_))) {
            session.ended = true;
        }
    }
    let any_alive = sessions.list.iter().any(|session| !session.ended);
    if let Some(term) = sessions.list.get_mut(active) {
        // The keyboard goes to the terminal on its first frames; the request takes effect on the
        // next frame, so ask again until the terminal has it.
        if !term.focused_once && term.focus_tries < 30 {
            response.request_focus();
            term.focus_tries = term.focus_tries.saturating_add(1);
            if focused {
                term.focused_once = true;
            }
        }
        if term.cols != cols || term.rows != rows {
            term.cols = cols;
            term.rows = rows;
            term.parser.set_size(nz(rows), nz(cols));
            let _ = term.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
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
            for event in events {
                if let Some(bytes) = bytes_for(&event) {
                    if term.writer.write_all(&bytes).is_err() {
                        term.ended = true;
                    }
                    let _ = term.writer.flush();
                    term.parser.screen_mut().set_scrollback(0);
                }
            }
        }
        draw(&painter, area, cell_w, cell_h, term, focused, &palette);
    } else {
        // Wrapped to the panel, so a long folder path stays readable.
        let hint = tlf!("Click Freebuff or Claude to start an AI agent in {dir}", dir = dir.display().to_string());
        let galley = painter.layout(hint, FontId::proportional(15.0), palette.muted, (area.width() - 24.0).max(80.0));
        painter.galley(area.center() - galley.size() / 2.0, galley, palette.muted);
    }
    if any_alive {
        child.ctx().request_repaint_after(Duration::from_millis(40));
    }
}

fn draw(painter: &egui::Painter, area: Rect, cell_w: f32, cell_h: f32, term: &Terminal, focused: bool, palette: &Palette) {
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
