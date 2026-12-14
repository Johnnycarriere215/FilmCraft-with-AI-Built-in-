//! One agent session that outlives the window: `filmcraft --agent-host <session folder>`.
//!
//! The Agent panel starts a host process for every agent it runs. The host owns the terminal (a
//! pty) and the agent in it, and keeps them alive after FilmCraft closes, so the next start of the
//! app finds the session again and shows what it is doing. The panel and the host talk through
//! files in the session folder, so the app holds no pipe that a close would break:
//!
//! - `meta` — `program=freebuff|claude|shell`, `cwd=<folder>`, `start=<unix seconds>`; the app
//!   writes it before it starts the host.
//! - `pid` — the host's process id; the app waits for it after the start.
//! - `out.log` — everything the agent printed, trimmed to the last [`LOG_LIMIT`] bytes so a
//!   session that runs all day costs the same memory as a fresh one.
//! - `in.fifo` — the keys the panel sends, written by the app and read by the host.
//! - `ctl.fifo` — one command a line: `resize <rows> <cols>`, `stop`.
//! - `status` — `exited <code>` once the agent ended; absent while it runs.
//!
//! The host holds `in.fifo` and `ctl.fifo` open for reading and writing, so a writer that comes
//! and goes (the panel, then a new window) never makes the agent see the end of its input.
//!
//! The host also answers the program's questions about the terminal (`terminal_replies`). A shell
//! asks what the terminal is, and where the cursor is, before it shows its prompt and reads keys;
//! it waits for the answers. With none, fish drew no prompt, so the Shell tab looked blank, and it
//! swallowed every key typed there. The host answers as an xterm does, with the cursor position of
//! the screen it keeps for that, and a fish or bash prompt appears and takes keys at once.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use vt100::Parser;

use super::terminal::{Program, path_env, which};

/// The bytes of output a session folder keeps; older output is dropped.
pub const LOG_LIMIT: u64 = 2 * 1024 * 1024;
const NAME: &str = "agent host";
/// The terminal size a session starts with, before the panel reports its own.
pub(crate) const START_ROWS: u16 = 30;
pub(crate) const START_COLS: u16 = 120;

/// A terminal size as the screen asks for it (never zero).
fn nonzero(value: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(value).unwrap_or(std::num::NonZeroU16::MIN)
}

/// The files of one session folder.
pub mod files {
    pub const META: &str = "meta";
    pub const PID: &str = "pid";
    pub const OUT: &str = "out.log";
    pub const INPUT: &str = "in.fifo";
    pub const CONTROL: &str = "ctl.fifo";
    pub const STATUS: &str = "status";
    /// `ok` while the host answers, `waiting` when keys wait on an agent that prints nothing: the
    /// host is alive, but the program in it stopped reading its input.
    pub const STATE: &str = "state";
}

/// How long keys may wait, with no output at all, before the session reads as not responding.
pub const QUIET_LIMIT: u64 = 10;

/// What the `state` file says: `waiting` when keys wait on a program that stopped reading them for
/// [`QUIET_LIMIT`] seconds, else `ok`.
pub fn activity(queued: usize, quiet: u64) -> &'static str {
    if queued > 0 && quiet >= QUIET_LIMIT { "waiting" } else { "ok" }
}

/// What the session folder `dir` last said about itself: `waiting` for a program that stopped
/// reading its keys. A folder without the file, or an older host, gives `None`.
pub fn waiting(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(files::STATE)).is_ok_and(|text| text.trim() == "waiting")
}

/// What the app writes into a session folder before it starts the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub program: Program,
    pub cwd: PathBuf,
    pub start: u64,
}

impl Meta {
    /// The text of the `meta` file.
    pub fn text(&self) -> String {
        format!("program={}\ncwd={}\nstart={}\n", self.program.slug(), self.cwd.display(), self.start)
    }

    /// Writes the `meta` file into the session folder `dir`.
    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::write(dir.join(files::META), self.text())
    }

    /// Reads the `meta` file of the session folder `dir`. A folder with no meta is no session.
    pub fn read(dir: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(dir.join(files::META)).ok()?;
        let mut program = None;
        let mut cwd = None;
        let mut start = None;
        for line in text.lines() {
            let (key, value) = line.split_once('=')?;
            match key {
                "program" => program = Program::from_slug(value),
                "cwd" => cwd = Some(PathBuf::from(value)),
                "start" => start = value.parse().ok(),
                _ => {}
            }
        }
        Some(Self { program: program?, cwd: cwd?, start: start? })
    }
}

/// A command from the panel, as one line of `ctl.fifo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Resize { rows: u16, cols: u16 },
    Stop,
}

impl Control {
    pub fn line(self) -> String {
        match self {
            Self::Resize { rows, cols } => format!("resize {rows} {cols}"),
            Self::Stop => "stop".to_owned(),
        }
    }

    /// The command a line of `ctl.fifo` gives, if it is one.
    pub fn parse(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        match words.next()? {
            "stop" => Some(Self::Stop),
            "resize" => {
                let rows = words.next()?.parse().ok()?;
                let cols = words.next()?.parse().ok()?;
                Some(Self::Resize { rows, cols })
            }
            _ => None,
        }
    }
}

/// Whether process `pid` runs now. A pid file of a host that died is stale.
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{pid}")).is_dir()
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

/// The end a finished session reports, from its `status` file.
pub fn status_of(dir: &Path) -> Option<i32> {
    let text = std::fs::read_to_string(dir.join(files::STATUS)).ok()?;
    text.split_whitespace().nth(1)?.parse().ok().or(Some(0))
}

/// The host's process id, from its `pid` file.
pub fn pid_of(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join(files::PID)).ok()?.trim().parse().ok()
}

/// Whether the session folder `dir` holds a session that runs now.
pub fn running(dir: &Path) -> bool {
    status_of(dir).is_none() && pid_of(dir).is_some_and(pid_alive)
}

/// Ends the host of `dir` and the agent in it at once, including a program that stopped answering.
/// The panel starts the host as the leader of its own process group, so the signal takes the whole
/// group: the host, the agent and anything the agent started.
pub fn kill(dir: &Path) {
    let Some(pid) = pid_of(dir) else { return };
    let quiet = |command: &mut std::process::Command| {
        command.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        let _ = command.status();
    };
    #[cfg(unix)]
    {
        quiet(std::process::Command::new("kill").args(["-KILL", &format!("-{pid}")]));
        quiet(std::process::Command::new("kill").args(["-KILL", &pid.to_string()]));
    }
    #[cfg(not(unix))]
    {
        quiet(std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]));
    }
}

/// Keeps `out.log` at [`LOG_LIMIT`] bytes: a session that prints megabytes for hours leaves the
/// last half of the limit behind, so the file and the panel's parser both stay small.
fn trim_log(path: &Path) {
    let Ok(meta) = std::fs::metadata(path) else { return };
    if meta.len() <= LOG_LIMIT {
        return;
    }
    let keep = (LOG_LIMIT / 2) as usize;
    let Ok(mut file) = std::fs::File::open(path) else { return };
    use std::io::Seek as _;
    if file.seek(std::io::SeekFrom::End(-(keep as i64))).is_err() {
        return;
    }
    let mut tail = Vec::with_capacity(keep);
    if file.read_to_end(&mut tail).is_err() {
        return;
    }
    let _ = std::fs::write(path, &tail);
}

/// What the terminal says back to the output at the start of a read.
enum Answer {
    /// A whole query of `len` bytes, and the reply to send.
    Whole { len: usize, reply: Vec<u8> },
    /// The start of a query whose end is in a later read.
    Waiting,
    /// No query starts here.
    Plain,
}

/// The answer to the query at the start of `bytes`. The kitty keyboard query (`ESC [ ? u`) is no
/// query here, so it gets no reply and the program keeps the classic keys the panel sends.
fn answer_at(bytes: &[u8], cursor: &mut dyn FnMut() -> (u16, u16)) -> Answer {
    const DA1: &[u8] = b"\x1b[?62;22c";
    const DA2: &[u8] = b"\x1b[>1;1;0c";
    const NAME: &[u8] = b"\x1bP>|filmcraft\x1b\\";
    const BACKGROUND: &[u8] = b"\x1b]11;rgb:1e1e/1e1e/1e1e\x1b\\";
    const FOREGROUND: &[u8] = b"\x1b]10;rgb:e5e5/e5e5/e5e5\x1b\\";
    let answers: [(&[u8], &[u8]); 10] = [
        (b"\x1b[0c", DA1),
        (b"\x1b[c", DA1),
        (b"\x1b[>0c", DA2),
        (b"\x1b[>c", DA2),
        (b"\x1b[>0q", NAME),
        (b"\x1b[>q", NAME),
        (b"\x1b]11;?\x07", BACKGROUND),
        (b"\x1b]11;?\x1b\\", BACKGROUND),
        (b"\x1b]10;?\x07", FOREGROUND),
        (b"\x1b]10;?\x1b\\", FOREGROUND),
    ];
    for (query, reply) in answers {
        if bytes.starts_with(query) {
            return Answer::Whole { len: query.len(), reply: reply.to_vec() };
        }
        if query.starts_with(bytes) {
            return Answer::Waiting;
        }
    }
    // Where the cursor is, in the screen the host keeps. A shell asks this before it reads keys and
    // waits for the answer, so a Shell tab that did not answer it took no key at all.
    const CURSOR: &[u8] = b"\x1b[6n";
    if bytes.starts_with(CURSOR) {
        let (row, col) = cursor();
        let reply = format!("\x1b[{};{}R", row.saturating_add(1), col.saturating_add(1));
        return Answer::Whole { len: CURSOR.len(), reply: reply.into_bytes() };
    }
    if CURSOR.starts_with(bytes) {
        return Answer::Waiting;
    }
    // A terminfo query (`ESC P + q <hex> ESC \`): this terminal has no such entry, which the
    // query's own form reports as "not supported".
    const TERMINFO: &[u8] = b"\x1bP+q";
    if let Some(rest) = bytes.strip_prefix(TERMINFO) {
        if let Some(end) = rest.windows(2).position(|pair| pair == b"\x1b\\".as_slice()) {
            let mut reply = b"\x1bP0+r".to_vec();
            reply.extend_from_slice(&rest[..end]);
            reply.extend_from_slice(b"\x1b\\");
            return Answer::Whole { len: TERMINFO.len() + end + 2, reply };
        }
        // A query that never ends is no query: do not hold on to it forever.
        return if bytes.len() < 64 { Answer::Waiting } else { Answer::Plain };
    }
    if TERMINFO.starts_with(bytes) {
        return Answer::Waiting;
    }
    Answer::Plain
}

/// The bytes the terminal sends back: the answer to every query in `bytes`, each as often as it is
/// asked, because a shell asks again before every prompt and waits each time. `pending` keeps the
/// start of a query split across two reads until its end arrives. `cursor` gives the position the
/// screen has now.
pub fn terminal_replies(pending: &mut Vec<u8>, bytes: &[u8], cursor: &mut dyn FnMut() -> (u16, u16)) -> Vec<u8> {
    let mut scan = std::mem::take(pending);
    scan.extend_from_slice(bytes);
    let mut replies = Vec::new();
    let mut at = 0;
    while at < scan.len() {
        if scan[at] != 0x1b {
            at += 1;
            continue;
        }
        match answer_at(&scan[at..], cursor) {
            Answer::Whole { len, reply } => {
                replies.extend(reply);
                at += len;
            }
            // The end of the query is in the next read: keep it from here.
            Answer::Waiting => break,
            Answer::Plain => at += 1,
        }
    }
    pending.extend_from_slice(&scan[at..]);
    replies
}

/// Appends `bytes` to the session's log, trimming it when it grew past the limit.
fn append_log(path: &Path, bytes: &[u8]) {
    use std::fs::OpenOptions;
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(bytes);
    }
    trim_log(path);
}

/// Makes the fifo `path`, unless it is there.
fn make_fifo(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    let status = std::process::Command::new("mkfifo")
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|error| format!("{NAME}: no mkfifo: {error}"))?;
    if !status.success() {
        return Err(format!("{NAME}: mkfifo {} failed", path.display()));
    }
    Ok(())
}

/// The time now, in unix seconds.
fn seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|since| since.as_secs()).unwrap_or(0)
}

/// Reads the control fifo `path` into `tx` until it closes; a bad line is skipped.
fn read_controls(path: PathBuf, tx: Sender<Control>) {
    let Ok(mut fifo) = std::fs::OpenOptions::new().read(true).write(true).open(&path) else { return };
    let mut pending = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match fifo.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                pending.extend_from_slice(&chunk[..n]);
                while let Some(at) = pending.iter().position(|byte| *byte == b'\n') {
                    let line: Vec<u8> = pending.drain(..=at).collect();
                    let text = String::from_utf8_lossy(&line);
                    if let Some(control) = Control::parse(text.trim())
                        && tx.send(control).is_err()
                    {
                        return;
                    }
                }
            }
        }
    }
}

/// Sends the keys the panel writes into `in.fifo` to the agent's writer thread. The queue never
/// blocks this thread: keys pressed at a program that stopped reading them are dropped, and the
/// `state` file says so, rather than holding the session.
fn pump_input(path: PathBuf, out: SyncSender<Vec<u8>>, queued: Arc<AtomicUsize>) {
    let Ok(mut fifo) = std::fs::OpenOptions::new().read(true).write(true).open(&path) else { return };
    let mut chunk = [0u8; 8192];
    loop {
        match fifo.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                queued.fetch_add(1, Ordering::Relaxed);
                match out.try_send(chunk[..n].to_vec()) {
                    Ok(()) => {}
                    Err(std::sync::mpsc::TrySendError::Full(_)) => {
                        queued.fetch_sub(1, Ordering::Relaxed);
                    }
                    Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                        queued.fetch_sub(1, Ordering::Relaxed);
                        return;
                    }
                }
            }
        }
    }
}

/// Runs the session in `dir` until its agent ends, then records the end in `status`.
///
/// This is the body of `filmcraft --agent-host <dir>`, a process of its own that the app starts
/// detached: the agent keeps working when the window closes, and the next window finds it.
pub fn main(dir: PathBuf) -> i32 {
    let Some(meta) = Meta::read(&dir) else {
        eprintln!("{NAME}: no {} in {}", files::META, dir.display());
        return 2;
    };
    let path = path_env(&meta.cwd);
    let mut command = match meta.program.command() {
        Some(name) => {
            let Some(file) = which(name, &path) else {
                let _ = std::fs::write(dir.join(files::STATUS), b"exited 127\n");
                eprintln!("{NAME}: {name} is not installed");
                return 127;
            };
            CommandBuilder::new(file)
        }
        None => {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "bash".to_owned());
            CommandBuilder::new(shell)
        }
    };
    command.cwd(&meta.cwd);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("PATH", path);
    if meta.program.is_node() {
        // A budget per agent, so several sessions fit on a modest machine.
        let inherited = std::env::var("NODE_OPTIONS").unwrap_or_default();
        if !inherited.contains("max-old-space-size") {
            let limit = format!("--max-old-space-size={}", super::terminal::MAX_HEAP_MB);
            command.env("NODE_OPTIONS", if inherited.trim().is_empty() { limit } else { format!("{inherited} {limit}") });
        }
    }
    let Ok(pair) = native_pty_system().openpty(PtySize { rows: START_ROWS, cols: START_COLS, pixel_width: 0, pixel_height: 0 }) else {
        eprintln!("{NAME}: no terminal");
        let _ = std::fs::write(dir.join(files::STATUS), b"exited 125\n");
        return 125;
    };
    let mut child = match pair.slave.spawn_command(command) {
        Ok(child) => child,
        Err(error) => {
            eprintln!("{NAME}: could not start: {error}");
            let _ = std::fs::write(dir.join(files::STATUS), b"exited 126\n");
            return 126;
        }
    };
    drop(pair.slave);
    let (input, control) = (dir.join(files::INPUT), dir.join(files::CONTROL));
    if let Err(error) = make_fifo(&input).and_then(|()| make_fifo(&control)) {
        eprintln!("{error}");
        let _ = child.kill();
        return 1;
    }
    let Ok(mut reader) = pair.master.try_clone_reader() else {
        let _ = child.kill();
        return 1;
    };
    let Ok(writer) = pair.master.take_writer() else {
        let _ = child.kill();
        return 1;
    };
    let _ = std::fs::write(dir.join(files::PID), std::process::id().to_string());
    let _ = std::fs::remove_file(dir.join(files::STATUS));
    // One thread owns the terminal's writer. A program that stopped reading its input fills the
    // terminal's buffer, and a write then waits for it; only this thread waits, so the log, the
    // controls and the window keep moving, and the session never holds the app.
    let (out_tx, out_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(64);
    let queued = Arc::new(AtomicUsize::new(0));
    let queued_for_writer = Arc::clone(&queued);
    std::thread::spawn(move || {
        let mut writer = writer;
        while let Ok(bytes) = out_rx.recv() {
            let written = writer.write_all(&bytes).is_ok() && writer.flush().is_ok();
            queued_for_writer.fetch_sub(1, Ordering::Relaxed);
            if !written {
                return;
            }
        }
    });
    // What the screen holds now: the cursor position the host reports when a program asks.
    let screen: Arc<Mutex<Parser>> = Arc::new(Mutex::new(Parser::new(nonzero(START_ROWS), nonzero(START_COLS), 0)));
    let log = dir.join(files::OUT);
    // When the program last printed anything: keys that wait after a long silence mean it stopped.
    let quiet = Arc::new(AtomicU64::new(seconds()));
    let quiet_for_reader = Arc::clone(&quiet);
    let screen_for_reader = Arc::clone(&screen);
    let replies_out = out_tx.clone();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        let mut tail = Vec::new();
        let mut cursor = || match screen_for_reader.lock() {
            Ok(parser) => parser.screen().cursor_position(),
            Err(_) => (0, 0),
        };
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    quiet_for_reader.store(seconds(), Ordering::Relaxed);
                    let bytes = &buffer[..n];
                    append_log(&log, bytes);
                    if let Ok(mut parser) = screen_for_reader.lock() {
                        parser.process(bytes);
                    }
                    // A shell waits for these answers before it shows its prompt and reads keys. The
                    // answers drop rather than hold the read when the program is not taking them.
                    let replies = terminal_replies(&mut tail, bytes, &mut cursor);
                    if !replies.is_empty() {
                        let _ = replies_out.try_send(replies);
                    }
                }
            }
        }
    });
    let input_queued = Arc::clone(&queued);
    std::thread::spawn(move || pump_input(input, out_tx, input_queued));
    let (ctl_tx, ctl_rx): (Sender<Control>, Receiver<Control>) = std::sync::mpsc::channel();
    let controls = control.clone();
    std::thread::spawn(move || read_controls(controls, ctl_tx));
    let master: Box<dyn MasterPty + Send> = pair.master;
    // The `state` file says whether the program still takes its keys, so the panel can show a session
    // that answers from one that stopped, and offer to end it.
    let state = dir.join(files::STATE);
    let _ = std::fs::write(&state, b"ok\n");
    let mut state_at = std::time::Instant::now();
    let code: i32 = loop {
        if let Ok(Some(status)) = child.try_wait() {
            break status.exit_code() as i32;
        }
        if state_at.elapsed() >= Duration::from_secs(1) {
            state_at = std::time::Instant::now();
            let silent = seconds().saturating_sub(quiet.load(Ordering::Relaxed));
            let _ = std::fs::write(&state, format!("{}\n", activity(queued.load(Ordering::Relaxed), silent)));
        }
        match ctl_rx.recv_timeout(Duration::from_millis(250)) {
            Ok(Control::Resize { rows, cols }) => {
                let _ = master.resize(PtySize { rows: rows.max(1), cols: cols.max(1), pixel_width: 0, pixel_height: 0 });
                if let Ok(mut parser) = screen.lock() {
                    parser.set_size(nonzero(rows), nonzero(cols));
                }
            }
            Ok(Control::Stop) => {
                let _ = child.kill();
                let _ = child.try_wait();
                break 0;
            }
            Err(_) => {}
        }
    };
    // The status goes last: the panel reads the log to its end and then sees the end.
    let _ = std::fs::write(dir.join(files::STATUS), format!("exited {code}\n"));
    // A moment for the panel to read the last output of a session nobody keeps open.
    std::thread::sleep(Duration::from_millis(400));
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that stopped taking its keys says so, and the panel can tell that from a program that
    /// is only thinking.
    #[test]
    fn a_session_that_stopped_taking_keys_says_so() {
        assert_eq!(activity(0, 0), "ok", "nothing waits on the program");
        assert_eq!(activity(3, QUIET_LIMIT - 1), "ok", "keys that wait while the program prints are normal");
        assert_eq!(activity(3, QUIET_LIMIT), "waiting");
        let folder = tempfile::tempdir().unwrap();
        assert!(!waiting(folder.path()), "a host without a state file does not claim to wait");
        std::fs::write(folder.path().join(files::STATE), "waiting\n").unwrap();
        assert!(waiting(folder.path()));
        std::fs::write(folder.path().join(files::STATE), "ok\n").unwrap();
        assert!(!waiting(folder.path()));
    }

    /// Ending a session that already went away is harmless: a stale pid is no process.
    #[test]
    fn ending_a_session_that_is_gone_does_nothing() {
        let folder = tempfile::tempdir().unwrap();
        kill(folder.path());
        std::fs::write(folder.path().join(files::PID), "4294967294").unwrap();
        kill(folder.path());
        assert!(!pid_alive(4_294_967_294));
    }

    #[test]
    fn a_session_meta_survives_a_round_trip() {
        let folder = tempfile::tempdir().unwrap();
        let meta = Meta { program: Program::Claude, cwd: PathBuf::from("/tmp/a project"), start: 42 };
        meta.write(folder.path()).unwrap();
        assert_eq!(Meta::read(folder.path()), Some(meta));
        assert_eq!(Meta::read(&folder.path().join("nowhere")), None, "a folder with no meta is no session");
    }

    #[test]
    fn control_lines_go_both_ways() {
        assert_eq!(Control::parse("resize 30 120"), Some(Control::Resize { rows: 30, cols: 120 }));
        assert_eq!(Control::parse("stop"), Some(Control::Stop));
        assert_eq!(Control::parse("resize 30"), None);
        assert_eq!(Control::parse(""), None);
        assert_eq!(Control::Resize { rows: 24, cols: 80 }.line(), "resize 24 80");
    }

    #[test]
    fn a_host_that_died_is_not_running_and_its_pid_is_not_alive() {
        let folder = tempfile::tempdir().unwrap();
        let meta = Meta { program: Program::Shell, cwd: folder.path().to_path_buf(), start: 1 };
        meta.write(folder.path()).unwrap();
        assert!(!running(folder.path()), "no pid file yet: not running");
        std::fs::write(folder.path().join(files::PID), std::process::id().to_string()).unwrap();
        assert!(running(folder.path()), "this test process is alive");
        std::fs::write(folder.path().join(files::PID), "4294967294").unwrap();
        assert!(!pid_alive(4_294_967_294), "no such process");
        assert!(!running(folder.path()), "a stale pid is not a running session");
        std::fs::write(folder.path().join(files::STATUS), "exited 0\n").unwrap();
        assert_eq!(status_of(folder.path()), Some(0));
        assert!(!running(folder.path()), "a finished session is not running");
    }

    /// The answers a shell waits for, split across reads and repeated, and none for plain output.
    #[test]
    fn the_host_answers_the_queries_a_shell_waits_for() {
        let mut cursor = || (4u16, 7u16);
        let mut tail = Vec::new();
        let replies = terminal_replies(&mut tail, b"\x1b]11;?\x1b\\\x1b[0c", &mut cursor);
        assert!(replies.starts_with(b"\x1b]11;rgb:"), "the background colour: {replies:?}");
        assert!(replies.ends_with(b"\x1b[?62;22c"), "the device attributes fish blocks on: {replies:?}");
        // A repeated question is answered again: fish asks before each prompt and waits each time.
        let again = terminal_replies(&mut tail, b"\x1b[0c", &mut cursor);
        assert_eq!(again.as_slice(), b"\x1b[?62;22c");
        // Where the cursor is: the query fish sent before it would read a key.
        let mut tail = Vec::new();
        assert_eq!(terminal_replies(&mut tail, b"\x1b[6n", &mut cursor).as_slice(), b"\x1b[5;8R", "row and column, counted from one");
        // A query split across two reads is answered once it is whole.
        let mut tail = Vec::new();
        assert!(terminal_replies(&mut tail, b"\x1b[", &mut cursor).is_empty());
        assert_eq!(terminal_replies(&mut tail, b"0c", &mut cursor).as_slice(), b"\x1b[?62;22c");
        // A lone ESC waits for the rest of its query.
        let mut tail = Vec::new();
        assert!(terminal_replies(&mut tail, b"\x1b", &mut cursor).is_empty());
        assert_eq!(terminal_replies(&mut tail, b"[0c", &mut cursor).as_slice(), b"\x1b[?62;22c");
        // The kitty keyboard query stays unanswered: the panel sends the classic keys.
        let mut tail = Vec::new();
        assert!(terminal_replies(&mut tail, b"\x1b[?u", &mut cursor).is_empty());
        // A terminfo entry this terminal has not: the query's own "not supported" reply.
        let mut tail = Vec::new();
        assert_eq!(terminal_replies(&mut tail, b"\x1bP+q696e646e\x1b\\", &mut cursor).as_slice(), b"\x1bP0+r696e646e\x1b\\");
        // Plain output sends nothing.
        let mut tail = Vec::new();
        assert!(terminal_replies(&mut tail, b"hello\r\n", &mut cursor).is_empty());
    }

    /// The screen the host keeps knows where the cursor is, which is what the reply reports.
    #[test]
    fn the_screen_knows_the_cursor_the_reply_reports() {
        let screen = Arc::new(Mutex::new(Parser::new(nonzero(START_ROWS), nonzero(START_COLS), 0)));
        screen.lock().unwrap().process(b"one\r\ntwo\x1b[3C");
        let mut cursor = || screen.lock().map(|parser| parser.screen().cursor_position()).unwrap_or((0, 0));
        let mut tail = Vec::new();
        assert_eq!(terminal_replies(&mut tail, b"\x1b[6n", &mut cursor).as_slice(), b"\x1b[2;7R", "the second row, three columns after the word");
    }

    #[test]
    fn a_long_log_keeps_its_tail() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join(files::OUT);
        let mut text = vec![b'a'; (LOG_LIMIT + 4096) as usize];
        text.extend_from_slice(b"last line\n");
        std::fs::write(&log, &text).unwrap();
        trim_log(&log);
        let kept = std::fs::metadata(&log).unwrap().len();
        assert!(kept <= LOG_LIMIT, "the log stays inside its limit: {kept}");
        assert!(kept >= LOG_LIMIT / 2, "the tail is kept, not the whole file: {kept}");
    }
}
