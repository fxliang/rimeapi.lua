//! Embed the original console in a PTY/ConPTY; readline owns input and completion.
use crate::workspace::{copy_tree, Workspace};
use anyhow::{ensure, Context, Result};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind};
use portable_pty::{native_pty_system, Child, ExitStatus, MasterPty, PtySize};
use ratatui::{
    buffer::Buffer,
    layout::{Margin, Rect},
    style::{Color, Modifier, Style},
    widgets::{Block, Borders, Clear, Padding, Paragraph, Widget},
    Frame,
};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::{
        mpsc::{self, Receiver, SyncSender, TrySendError},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

enum Output {
    Error(String),
    Eof,
}

pub struct Console {
    child: Box<dyn Child + Send + Sync>,
    input: Option<SyncSender<Vec<u8>>>,
    output: Option<Receiver<Output>>,
    master: Option<Box<dyn MasterPty + Send>>,
    directory: Option<tempfile::TempDir>,
    parser: Arc<Mutex<vt100::Parser>>,
    eof: bool,
    exited: Option<(ExitStatus, Instant)>,
}

// Keep reading even after the receiver goes away. ConPTY may flush output while
// closing; its reader must drain concurrently to avoid blocking ClosePseudoConsole.
fn reader(
    mut pipe: impl Read + Send + 'static,
    tx: SyncSender<Output>,
    parser: Arc<Mutex<vt100::Parser>>,
    input: SyncSender<Vec<u8>>,
) {
    std::thread::spawn(move || {
        let mut buffer = [0; 4096];
        let mut queries = vte::Parser::new();
        let mut handler = QueryHandler::default();
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    let mut parser = parser.lock().unwrap();
                    let mut begin = 0;
                    for (index, byte) in buffer[..n].iter().enumerate() {
                        queries.advance(&mut handler, *byte);
                        if let Some(query) = handler.query.take() {
                            parser.process(&buffer[begin..=index]);
                            begin = index + 1;
                            let (row, col) = parser.screen().cursor_position();
                            let reply = match query {
                                Query::Cursor => format!("\x1b[{};{}R", row + 1, col + 1),
                                Query::Status => "\x1b[0n".into(),
                                Query::Attributes => "\x1b[?1;2c".into(),
                            };
                            if let Err(e) = input.try_send(reply.into_bytes()) {
                                let _ = tx.try_send(Output::Error(format!(
                                    "Console terminal reply: {e}"
                                )));
                            }
                        }
                    }
                    parser.process(&buffer[begin..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => break,
                #[cfg(unix)]
                Err(e) if e.raw_os_error() == Some(libc::EIO) => break, // PTY slave closed.
                Err(e) => {
                    let _ = tx.send(Output::Error(format!("Console output error: {e}")));
                    break;
                }
            }
        }
        let _ = tx.send(Output::Eof);
    });
}

enum Query {
    Cursor,
    Status,
    Attributes,
}

#[derive(Default)]
struct QueryHandler {
    query: Option<Query>,
}

impl vte::Perform for QueryHandler {
    fn csi_dispatch(
        &mut self,
        params: &vte::Params,
        intermediates: &[u8],
        ignore: bool,
        action: char,
    ) {
        if ignore || !intermediates.is_empty() {
            return;
        }
        let value = params
            .iter()
            .next()
            .and_then(|value| value.first())
            .copied()
            .unwrap_or(0);
        self.query = match (action, value) {
            ('n', 6) => Some(Query::Cursor),
            ('n', 5) => Some(Query::Status),
            ('c', 0) => Some(Query::Attributes),
            _ => None,
        };
    }
}

fn block() -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .padding(Padding::new(2, 2, 1, 1))
        .title(crate::i18n::text("Try copy · exit: finish · Ctrl+]: close"))
}

pub fn viewport(area: Rect) -> Rect {
    let popup = popup(area);
    let inner = content_area(popup);
    Rect::new(
        inner.x,
        inner.y,
        inner.width,
        inner.height.saturating_sub(1),
    )
}

fn content_area(popup: Rect) -> Rect {
    let inner = block().inner(popup);
    let x = inner.x.min(popup.right());
    let y = inner.y.min(popup.bottom());
    Rect::new(
        x,
        y,
        inner.width.min(popup.right() - x),
        inner.height.min(popup.bottom() - y),
    )
}

fn popup(area: Rect) -> Rect {
    area.inner(Margin::new(
        if area.width > 30 { 3 } else { 0 },
        if area.height > 12 { 2 } else { 0 },
    ))
}

impl Console {
    pub fn start(
        ws: &Workspace,
        runtime: &Path,
        lua: Option<&Path>,
        width: u16,
        height: u16,
    ) -> Result<Self> {
        let runtime = runtime
            .canonicalize()
            .context("console runtime directory")?;
        let script = runtime.join("rime_api_console.lua");
        ensure!(
            script.is_file(),
            "runtime must contain rime_api_console.lua"
        );
        let lua = lua
            .map(Path::to_path_buf)
            .unwrap_or_else(|| runtime.join(if cfg!(windows) { "lua.exe" } else { "lua" }))
            .canonicalize()
            .context("Lua executable missing; use --lua /path/to/lua")?;
        let runs = ws.root.join("runs");
        fs::create_dir_all(&runs)?;
        // RAII covers partial-copy and spawn failures as well as normal completion.
        let directory = tempfile::Builder::new().prefix("try-").tempdir_in(runs)?;
        for name in ["user", "shared"] {
            copy_tree(
                &ws.root.join("work").join(name),
                &directory.path().join(name),
                true,
            )?;
        }
        fs::create_dir(directory.path().join("log"))?;
        let mut cmd = crate::lua_process::pty_command(&lua, &runtime, directory.path())?;
        cmd.arg(crate::lua_process::child_path(&script)?);
        for name in ["user", "log", "shared"] {
            cmd.arg(crate::lua_process::child_path(
                &directory.path().join(name),
            )?);
        }
        let size = pty_size(width, height);
        let pair = native_pty_system()
            .openpty(size)
            .context("create console terminal (Windows requires ConPTY)")?;
        // Acquire handles before spawning, so an error cannot leave a child behind.
        let output_reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let (out_tx, output) = mpsc::sync_channel(64);
        let (in_tx, in_rx) = mpsc::sync_channel::<Vec<u8>>(64);
        let parser = Arc::new(Mutex::new(vt100::Parser::new(size.rows, size.cols, 1000)));
        let errors = out_tx.clone();
        std::thread::spawn(move || {
            while let Ok(bytes) = in_rx.recv() {
                if let Err(e) = writer.write_all(&bytes).and_then(|_| writer.flush()) {
                    let _ = errors.try_send(Output::Error(format!("Console input error: {e}")));
                    break;
                }
            }
        });
        // ConPTY inherits a cursor by requesting CSI 6n during startup. Its
        // output pump and query replies must be running BEFORE spawning Lua.
        reader(output_reader, out_tx, parser.clone(), in_tx.clone());
        let child = pair
            .slave
            .spawn_command(cmd)
            .context("start rime_api_console.lua in terminal")?;
        drop(pair.slave);
        let console = Self {
            child,
            input: Some(in_tx),
            output: Some(output),
            master: Some(pair.master),
            directory: Some(directory),
            parser,
            eof: false,
            exited: None,
        };
        Ok(console)
    }

    pub fn resize(&mut self, width: u16, height: u16) -> Result<()> {
        let size = pty_size(width, height);
        if self.parser.lock().unwrap().screen().size() != (size.rows, size.cols) {
            self.master
                .as_ref()
                .context("console closed")?
                .resize(size)?;
            self.parser.lock().unwrap().set_size(size.rows, size.cols);
        }
        Ok(())
    }

    fn send(&mut self, bytes: &[u8]) -> Result<()> {
        ensure!(bytes.len() <= 16_396, "console input exceeds 16 KB");
        match self
            .input
            .as_ref()
            .context("console closed")?
            .try_send(bytes.to_vec())
        {
            Ok(()) => self.parser.lock().unwrap().set_scrollback(0),
            Err(TrySendError::Full(_)) => anyhow::bail!("Console input is busy; try again."),
            Err(TrySendError::Disconnected(_)) => anyhow::bail!("Console input closed."),
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Result<Option<ExitStatus>> {
        // Bounded work per frame, even if a plugin produces endless output.
        for _ in 0..128 {
            match self.output.as_ref().context("console closed")?.try_recv() {
                Ok(Output::Error(error)) => anyhow::bail!(error),
                Ok(Output::Eof) => self.eof = true,
                Err(_) => break,
            }
        }
        if self.exited.is_none() {
            self.exited = self
                .child
                .try_wait()?
                .map(|status| (status, Instant::now()));
        }
        Ok(self.exited.as_ref().and_then(|(status, at)| {
            // Do not wait forever on pipes inherited by plugin-spawned processes.
            (self.eof || at.elapsed() > Duration::from_millis(500)).then(|| status.clone())
        }))
    }

    pub fn text(&self) -> String {
        self.parser.lock().unwrap().screen().contents()
    }

    fn scroll(&mut self, amount: isize) {
        let mut parser = self.parser.lock().unwrap();
        let position = parser.screen().scrollback().saturating_add_signed(amount);
        parser.set_scrollback(position);
    }

    pub fn handle_event(&mut self, event: &Event) -> Result<()> {
        match event {
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollUp => self.scroll(5),
                MouseEventKind::ScrollDown => self.scroll(-5),
                _ => {}
            },
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::PageUp if key.modifiers.contains(KeyModifiers::SHIFT) => self.scroll(10),
                KeyCode::PageDown if key.modifiers.contains(KeyModifiers::SHIFT) => {
                    self.scroll(-10)
                }
                _ => {
                    let application_cursor =
                        self.parser.lock().unwrap().screen().application_cursor();
                    if let Some(bytes) = key_bytes(*key, application_cursor) {
                        self.send(&bytes)?;
                    }
                }
            },
            Event::Paste(text) => {
                ensure!(text.len() <= 16_384, "console paste exceeds 16 KB");
                let bytes = if self.parser.lock().unwrap().screen().bracketed_paste() {
                    format!("\x1b[200~{text}\x1b[201~")
                } else {
                    // The original readline has no bracketed-paste protocol. Avoid
                    // turning pasted line breaks into unintended command submissions.
                    text.replace("\r\n", " ").replace(['\r', '\n'], " ")
                };
                self.send(bytes.as_bytes())?;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn render(&self, frame: &mut Frame) {
        let parser = self.parser.lock().unwrap();
        let popup = popup(frame.area());
        let block = block();
        let inner = content_area(popup);
        let view = viewport(frame.area());
        frame.render_widget(Clear, popup);
        frame.render_widget(block, popup);
        frame.render_widget(TerminalView(parser.screen()), view);
        if inner.height > 0 {
            frame.render_widget(
                Paragraph::new(crate::i18n::text(
                    "Tab complete · ↑↓ history · Shift+PgUp/PgDn scroll",
                )),
                Rect::new(inner.x, inner.bottom() - 1, inner.width, 1),
            );
        }
        let screen = parser.screen();
        let (row, col) = screen.cursor_position();
        if !screen.hide_cursor()
            && screen.scrollback() == 0
            && row < view.height
            && col < view.width
        {
            frame.set_cursor_position((view.x + col, view.y + row));
        }
    }

    pub fn finish(mut self) -> Result<()> {
        self.stop()?;
        self.directory
            .take()
            .context("console directory")?
            .close()
            .context("clean console temporary directory")
    }

    fn stop(&mut self) -> Result<()> {
        self.input.take();
        if self.child.try_wait()?.is_none() {
            if let Err(error) = self.child.kill() {
                // A process may exit between try_wait and kill (notably on Windows).
                if self.child.try_wait()?.is_none() {
                    return Err(error).context("stop console");
                }
            }
        }
        self.child.wait().context("reap console")?;
        self.output.take(); // Release a reader blocked sending to the bounded queue.
        self.master.take(); // Close ConPTY while its output reader is still draining.
        Ok(())
    }
}

fn pty_size(width: u16, height: u16) -> PtySize {
    PtySize {
        rows: height.clamp(1, i16::MAX as u16),
        cols: width.clamp(1, i16::MAX as u16),
        pixel_width: 0,
        pixel_height: 0,
    }
}

pub fn close_key(event: &Event) -> bool {
    // Legacy Unix terminals encode Ctrl+] as GS; crossterm reports that byte
    // as Ctrl+5. Windows/enhanced keyboard events retain the ']' key.
    matches!(event, Event::Key(key) if key.kind != KeyEventKind::Release
        && matches!(key.code, KeyCode::Char(']' | '5')) && key.modifiers.contains(KeyModifiers::CONTROL))
}

fn key_bytes(key: KeyEvent, application_cursor: bool) -> Option<Vec<u8>> {
    let modifiers = key.modifiers;
    let modifier = 1
        + u8::from(modifiers.contains(KeyModifiers::SHIFT))
        + 2 * u8::from(modifiers.contains(KeyModifiers::ALT))
        + 4 * u8::from(modifiers.contains(KeyModifiers::CONTROL));
    let cursor = |suffix: char| {
        if modifier != 1 {
            format!("\x1b[1;{modifier}{suffix}")
        } else if application_cursor {
            format!("\x1bO{suffix}")
        } else {
            format!("\x1b[{suffix}")
        }
    };
    let special = |number| {
        if modifier == 1 {
            format!("\x1b[{number}~")
        } else {
            format!("\x1b[{number};{modifier}~")
        }
    };
    let mut alt_prefix = false;
    let text = match key.code {
        KeyCode::Char(c) => {
            alt_prefix = modifiers.contains(KeyModifiers::ALT);
            if modifiers.contains(KeyModifiers::CONTROL) {
                let c = c.to_ascii_uppercase();
                match c {
                    '@'..='_' => ((c as u8) & 0x1f) as char,
                    '4'..='7' => ((c as u8) - b'4' + 0x1c) as char,
                    ' ' => '\0',
                    '?' => '\x7f',
                    _ => return None,
                }
                .to_string()
            } else {
                c.to_string()
            }
        }
        KeyCode::Enter => "\r".into(),
        KeyCode::Tab => "\t".into(),
        KeyCode::BackTab => "\x1b[Z".into(),
        KeyCode::Backspace => "\x7f".into(),
        KeyCode::Esc => "\x1b".into(),
        KeyCode::Up => cursor('A'),
        KeyCode::Down => cursor('B'),
        KeyCode::Right => cursor('C'),
        KeyCode::Left => cursor('D'),
        KeyCode::Home => cursor('H'),
        KeyCode::End => cursor('F'),
        KeyCode::Insert => special(2),
        KeyCode::Delete => special(3),
        KeyCode::PageUp => special(5),
        KeyCode::PageDown => special(6),
        KeyCode::F(n @ 1..=4) if modifier == 1 => format!("\x1bO{}", (b'P' + n - 1) as char),
        KeyCode::F(n @ 1..=4) => format!("\x1b[1;{modifier}{}", (b'P' + n - 1) as char),
        KeyCode::F(n @ 5..=12) => special([15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)]),
        _ => return None,
    };
    let mut bytes = text.into_bytes();
    if alt_prefix {
        bytes.insert(0, 0x1b);
    }
    Some(bytes)
}

struct TerminalView<'a>(&'a vt100::Screen);

impl Widget for TerminalView<'_> {
    fn render(self, area: Rect, buffer: &mut Buffer) {
        for row in 0..area.height {
            for col in 0..area.width {
                let Some(cell) = self.0.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let mut style = Style::default()
                    .fg(color(cell.fgcolor()))
                    .bg(color(cell.bgcolor()));
                for (enabled, modifier) in [
                    (cell.bold(), Modifier::BOLD),
                    (cell.italic(), Modifier::ITALIC),
                    (cell.underline(), Modifier::UNDERLINED),
                    (cell.inverse(), Modifier::REVERSED),
                ] {
                    if enabled {
                        style = style.add_modifier(modifier);
                    }
                }
                let contents = cell.contents();
                buffer[(area.x + col, area.y + row)]
                    .set_symbol(if contents.is_empty() { " " } else { &contents })
                    .set_style(style);
            }
        }
    }
}

fn color(color: vt100::Color) -> Color {
    match color {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(index) => Color::Indexed(index),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        // Stop the process before TempDir removes its files (also on UI errors).
        let _ = self.stop();
    }
}

#[cfg(test)]
mod terminal_tests {
    use super::*;

    #[test]
    fn readline_keys_and_modifiers_are_forwarded_without_stealing_escape() {
        for (key, expected) in [
            (KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), "\x1b"),
            (KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), "\t"),
            (
                KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
                "\x1b[Z",
            ),
            (KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), "\x1b[A"),
            (
                KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE),
                "\x1b[6~",
            ),
            (KeyEvent::new(KeyCode::Home, KeyModifiers::NONE), "\x1b[H"),
            (
                KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE),
                "\x1b[3~",
            ),
            (
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                "\x03",
            ),
            (
                KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL),
                "\x1a",
            ),
            (
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT),
                "\x1bx",
            ),
            (KeyEvent::new(KeyCode::Char('中'), KeyModifiers::NONE), "中"),
        ] {
            assert!(!close_key(&Event::Key(key)));
            assert_eq!(key_bytes(key, false).unwrap(), expected.as_bytes());
        }
        assert!(close_key(&Event::Key(KeyEvent::new(
            KeyCode::Char(']'),
            KeyModifiers::CONTROL
        ))));
        assert!(close_key(&Event::Key(KeyEvent::new(
            KeyCode::Char('5'),
            KeyModifiers::CONTROL
        ))));
        assert_eq!(
            key_bytes(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE), true).unwrap(),
            b"\x1bOD"
        );
        assert_eq!(
            key_bytes(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL), false).unwrap(),
            b"\x1b[1;5C"
        );
    }

    #[test]
    fn terminal_sequences_colors_and_wide_cells_stay_inside_the_viewport() {
        let mut parser = vt100::Parser::new(4, 20, 0);
        parser.process(b"\x1b[2J\x1b[2;3H\x1b[31m");
        // Split UTF-8 and escape sequences exactly as a PTY stream may deliver them.
        for byte in "候选".as_bytes() {
            parser.process(&[*byte]);
        }
        parser.process(b"\x1b[0m\x1b]52;c;ignored\x07");
        let mut buffer = Buffer::filled(Rect::new(0, 0, 32, 10), ratatui::buffer::Cell::new("."));
        TerminalView(parser.screen()).render(Rect::new(5, 4, 20, 4), &mut buffer);
        assert_eq!(buffer[(7, 5)].symbol(), "候");
        assert_eq!(buffer[(9, 5)].symbol(), "选");
        assert_eq!(buffer[(7, 5)].fg, Color::Indexed(1));
        assert_eq!(buffer[(4, 5)].symbol(), ".");
        assert_eq!(buffer[(25, 5)].symbol(), ".");
        assert!(!parser.screen().contents().contains("ignored"));
    }

    #[test]
    fn viewport_retains_padding_and_handles_small_terminals() {
        assert_eq!(viewport(Rect::new(0, 0, 140, 36)), Rect::new(6, 4, 128, 27));
        for width in 0..16 {
            for height in 0..10 {
                let view = viewport(Rect::new(0, 0, width, height));
                assert!(view.right() <= width && view.bottom() <= height);
            }
        }
    }

    #[test]
    fn terminal_handshake_is_answered_without_waiting_for_the_ui() {
        let parser = Arc::new(Mutex::new(vt100::Parser::new(24, 80, 0)));
        let (tx, output) = mpsc::sync_channel(64);
        let (input, replies) = mpsc::sync_channel(64);
        reader(
            std::io::Cursor::new("中\x1b[6n\x1b[5n".as_bytes().to_vec()),
            tx,
            parser.clone(),
            input,
        );
        assert_eq!(
            replies.recv_timeout(Duration::from_secs(2)).unwrap(),
            b"\x1b[1;3R"
        );
        assert_eq!(
            replies.recv_timeout(Duration::from_secs(2)).unwrap(),
            b"\x1b[0n"
        );
        assert!(matches!(
            output.recv_timeout(Duration::from_secs(2)).unwrap(),
            Output::Eof
        ));
        assert_eq!(parser.lock().unwrap().screen().contents(), "中");
    }
}

#[cfg(all(test, windows))]
mod native_tests {
    use super::*;

    #[test]
    #[ignore = "requires bundled lua.exe, librime and shared data in the repository root"]
    fn canonical_paths_support_native_logs_and_user_database() {
        let runtime = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let temp = tempfile::Builder::new()
            .prefix("rime console paths ")
            .tempdir()
            .unwrap();
        let user = temp.path().join("source user");
        fs::create_dir(&user).unwrap();
        fs::write(
            user.join("default.custom.yaml"),
            "patch:\n  schema_list:\n    - schema: luna_pinyin\n  menu/page_size: 3\n",
        )
        .unwrap();
        let ws = Workspace::init(
            &temp.path().join("workspace with spaces"),
            &user,
            &runtime.join("shared"),
        )
        .unwrap();
        let mut console = Console::start(&ws, &runtime, None, 100, 32).unwrap();
        let run = console.directory.as_ref().unwrap().path().to_owned();
        assert!(run.as_os_str().to_string_lossy().starts_with(r"\\?\"));
        wait_for(&mut console, "schema: luna_pinyin");
        // Exercise the original readline's menu, Escape and session history.
        console.send(b"print \t").unwrap();
        wait_for(&mut console, "console command");
        assert!(console.text().contains("schema list"), "{}", console.text());
        console.send(b"\x1b").unwrap();
        wait_until(&mut console, |text| !text.contains("console command"));
        console.send(b"schema list\r").unwrap();
        wait_for(&mut console, "cangjie5");
        console.send(b"\x1b[A").unwrap();
        wait_for(&mut console, "> print schema list");
        console.send(b"\x1b[H").unwrap();
        for _ in 0.."print schema list".len() {
            console.send(b"\x1b[3~").unwrap();
        }
        console.send(b"a\r").unwrap();
        wait_for(&mut console, "(of size 3)");
        assert!(console.text().contains("啊"), "{}", console.text());
        console.resize(90, 28).unwrap();
        assert_eq!(console.parser.lock().unwrap().screen().size(), (28, 90));
        console.send(b"exit\r").unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Some(status) = console.poll().unwrap() {
                assert!(status.success(), "{}", console.text());
                break;
            }
            assert!(
                Instant::now() < deadline,
                "console hung: {}",
                console.text()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let output = console.text();
        assert!(
            output.contains("啊") && output.contains("(of size 3)"),
            "{output}"
        );
        let lower = output.to_lowercase();
        for message in [
            "could not create logging",
            "error opening db",
            "db recovery failed",
        ] {
            assert!(!lower.contains(message), "{output}");
        }
        assert!(
            fs::read_dir(run.join("log")).unwrap().any(|entry| {
                let entry = entry.unwrap();
                entry.file_type().unwrap().is_file() && entry.metadata().unwrap().len() > 0
            }),
            "no Rime logs: {output}"
        );
        assert!(
            run.join("user/luna_pinyin.userdb/CURRENT").is_file(),
            "no user database: {output}"
        );
        console.finish().unwrap();
        assert!(!run.exists());
        // Closing while readline is waiting must also stop ConPTY and clean up.
        let mut console = Console::start(&ws, &runtime, None, 100, 32).unwrap();
        let run = console.directory.as_ref().unwrap().path().to_owned();
        wait_for(&mut console, "schema: luna_pinyin");
        console.finish().unwrap();
        assert!(!run.exists());
    }

    fn wait_for(console: &mut Console, needle: &str) {
        wait_until(console, |text| text.contains(needle));
    }

    fn wait_until(console: &mut Console, check: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let status = console.poll().unwrap();
            let text = console.text();
            if check(&text) {
                return;
            }
            assert!(status.is_none(), "console exited early: {text}");
            assert!(Instant::now() < deadline, "console did not update: {text}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn fixture(script: &str) -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        for name in ["user", "shared"] {
            fs::create_dir(dir.path().join(name)).unwrap();
            fs::write(dir.path().join(name).join("test.yaml"), "original").unwrap();
        }
        let ws = Workspace::init(
            &dir.path().join("workspace"),
            &dir.path().join("user"),
            &dir.path().join("shared"),
        )
        .unwrap();
        fs::write(ws.root.join("work/user/test.yaml"), "edited").unwrap();
        fs::write(dir.path().join("rime_api_console.lua"), script).unwrap();
        (dir, ws)
    }

    fn complete(console: &mut Console) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = console.poll().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "console did not finish");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn console_uses_disposable_draft_directories_and_preserves_acceptance() {
        let (dir, ws) = fixture(
            r#"
test -t 0 && test -t 1 && test -t 2 || exit 10
test "$(cat "$1/test.yaml")" = edited || exit 11
test "$(cat "$3/test.yaml")" = original || exit 12
test -d "$2" || exit 13
echo 'changed in console' > "$1/test.yaml"
echo 'ready 中文'
read -r line
echo "received:$line"
"#,
        );
        fs::create_dir_all(ws.root.join("reports")).unwrap();
        fs::write(ws.root.join("reports/latest.json"), "existing report").unwrap();
        let revision = ws.revision().unwrap();
        let mut console =
            Console::start(&ws, dir.path(), Some(Path::new("/bin/sh")), 100, 32).unwrap();
        let run = console.directory.as_ref().unwrap().path().to_path_buf();
        console.send(b"exit\r").unwrap();
        assert!(complete(&mut console).success());
        assert!(console.text().contains("received:exit"));
        assert!(console.text().contains("ready 中文"));
        console.finish().unwrap();
        assert!(!run.exists());
        assert_eq!(revision, ws.revision().unwrap());
        assert_eq!(
            fs::read_to_string(ws.root.join("reports/latest.json")).unwrap(),
            "existing report"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("user/test.yaml")).unwrap(),
            "original"
        );
        assert!(!ws.root.join("suite.json").exists());
    }

    #[test]
    fn nonzero_exit_preserves_stderr_and_cleans_up() {
        let (dir, ws) = fixture("echo 'deployment failed' >&2\nexit 7\n");
        let mut console =
            Console::start(&ws, dir.path(), Some(Path::new("/bin/sh")), 100, 32).unwrap();
        assert_eq!(complete(&mut console).exit_code(), 7);
        assert!(console.text().contains("deployment failed"));
        console.finish().unwrap();
        assert_eq!(fs::read_dir(ws.root.join("runs")).unwrap().count(), 0);
    }

    #[test]
    fn dropping_console_kills_and_reaps_before_removing_directory() {
        let (dir, ws) = fixture("read -r line\n");
        let console = Console::start(&ws, dir.path(), Some(Path::new("/bin/sh")), 100, 32).unwrap();
        let pid = console.child.process_id().unwrap();
        let run = console.directory.as_ref().unwrap().path().to_path_buf();
        drop(console);
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
        assert!(!run.exists());
    }

    #[test]
    fn spawn_and_copy_errors_remove_partial_run() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (dir, ws) = fixture("exit 0");
        let invalid = dir.path().join("not-executable");
        fs::write(&invalid, "invalid").unwrap();
        fs::set_permissions(&invalid, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(Console::start(&ws, dir.path(), Some(&invalid), 100, 32).is_err());
        assert_eq!(fs::read_dir(ws.root.join("runs")).unwrap().count(), 0);
        symlink(
            dir.path().join("user/test.yaml"),
            ws.root.join("work/shared/link"),
        )
        .unwrap();
        assert!(Console::start(&ws, dir.path(), Some(Path::new("/bin/sh")), 100, 32).is_err());
        assert_eq!(fs::read_dir(ws.root.join("runs")).unwrap().count(), 0);
    }

    #[test]
    fn resizing_updates_the_child_terminal_dimensions() {
        let (dir, ws) = fixture(
            "printf 'SIZE:'; stty size\nread -r line\nprintf 'RESIZED:'; stty size\nread -r line\n",
        );
        let mut console =
            Console::start(&ws, dir.path(), Some(Path::new("/bin/sh")), 80, 24).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !console.text().contains("SIZE:24 80") {
            console.poll().unwrap();
            assert!(Instant::now() < deadline, "{}", console.text());
            std::thread::sleep(Duration::from_millis(10));
        }
        console.resize(120, 30).unwrap();
        console.send(b"go\r").unwrap();
        while !console.text().contains("RESIZED:30 120") {
            console.poll().unwrap();
            assert!(Instant::now() < deadline, "{}", console.text());
            std::thread::sleep(Duration::from_millis(10));
        }
        console.finish().unwrap();
    }

    #[test]
    fn closing_an_output_flood_does_not_block_the_terminal() {
        let (dir, ws) = fixture("while :; do printf 'output flood line\\n'; done\n");
        let console = Console::start(&ws, dir.path(), Some(Path::new("/bin/sh")), 80, 24).unwrap();
        // The output pump must keep draining even without UI polls.
        std::thread::sleep(Duration::from_millis(100));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            tx.send(console.finish()).unwrap();
        });
        rx.recv_timeout(Duration::from_secs(5))
            .expect("closing terminal deadlocked")
            .unwrap();
    }

    #[test]
    fn pipe_decoder_handles_split_multibyte_characters() {
        struct SingleByte(std::io::Cursor<Vec<u8>>);
        impl Read for SingleByte {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(&mut buffer[..1])
            }
        }
        let (tx, rx) = mpsc::sync_channel(64);
        let (input, _input_rx) = mpsc::sync_channel(64);
        let parser = Arc::new(Mutex::new(vt100::Parser::new(24, 80, 0)));
        reader(
            SingleByte(std::io::Cursor::new("候选🙂\n".as_bytes().to_vec())),
            tx,
            parser.clone(),
            input,
        );
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            Output::Eof
        ));
        assert_eq!(parser.lock().unwrap().screen().contents().trim(), "候选🙂");
    }
}
