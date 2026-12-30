use anyhow::Result;
use crossterm::{
    cursor::Show,
    event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io;

pub type Screen = Terminal<CrosstermBackend<io::Stdout>>;

/// Human-readable paths only. Never feed this back into filesystem operations,
/// persisted manifests, hashes or path-confinement checks.
pub fn display_path(path: &std::path::Path) -> String {
    let value = path.to_string_lossy();
    if let Some(rest) = value.strip_prefix(r"\\?\UNC\") {
        let mut parts = rest.splitn(3, '\\');
        if parts.next().is_some_and(|p| !p.is_empty())
            && parts.next().is_some_and(|p| !p.is_empty())
        {
            return format!(r"\\{rest}");
        }
    }
    if let Some(rest) = value.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\'
        {
            return rest.to_owned();
        }
    }
    // Device namespaces (Volume GUIDs, GLOBALROOT, pipes, etc.) are not normal
    // drive/UNC paths. Preserve them rather than invent a different location.
    value.into_owned()
}

/// Display only: filesystem operations always use the complete absolute path.
pub fn short_path(path: &std::path::Path, width: usize) -> String {
    let full = display_path(path);
    if full.chars().count() <= width {
        return full;
    }
    let tail: String = full.chars().rev().take(width.saturating_sub(1)).collect();
    format!("…{}", tail.chars().rev().collect::<String>())
}

pub fn submit_key(key: &crossterm::event::KeyEvent) -> bool {
    use crossterm::event::{KeyCode, KeyModifiers};
    key.code == KeyCode::F(2)
        || (key.code == KeyCode::Char('s') && key.modifiers.contains(KeyModifiers::CONTROL))
}

pub struct Session {
    pub screen: Screen,
}

impl Session {
    pub fn new() -> Result<Self> {
        terminal::enable_raw_mode()?;
        // Restore terminal state even if acquiring the screen fails.
        let result = (|| {
            execute!(
                io::stdout(),
                EnterAlternateScreen,
                EnableBracketedPaste,
                EnableMouseCapture
            )?;
            Ok(Self {
                screen: Terminal::new(CrosstermBackend::new(io::stdout()))?,
            })
        })();
        if result.is_err() {
            restore();
        }
        result
    }
}

fn restore() {
    let _ = terminal::disable_raw_mode();
    let _ = execute!(
        io::stdout(),
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen,
        Show
    );
}

/// Raw mode disables the terminal driver's VSUSP handling. Restore the shell's
/// terminal before stopping, and rebuild the TUI after `fg` / SIGCONT.
pub fn suspend(event: &crossterm::event::Event, screen: &mut Screen) -> Result<bool> {
    #[cfg(unix)]
    {
        use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
        if matches!(event, Event::Key(key) if key.kind == KeyEventKind::Press
            && key.code == KeyCode::Char('z') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            restore();
            // SAFETY: raise accepts the platform's valid SIGTSTP constant. Its
            // default job-control action suspends this process, not the shell.
            let result = unsafe { libc::raise(libc::SIGTSTP) };
            terminal::enable_raw_mode()?;
            execute!(
                io::stdout(),
                EnterAlternateScreen,
                EnableBracketedPaste,
                EnableMouseCapture
            )?;
            screen.autoresize()?;
            screen.clear()?;
            if result != 0 {
                return Err(io::Error::last_os_error().into());
            }
            return Ok(true);
        }
    }
    #[cfg(not(unix))]
    let _ = (event, screen);
    Ok(false)
}

impl Drop for Session {
    fn drop(&mut self) {
        restore();
    }
}

pub fn printable(s: &str) -> String {
    // Windows subprocess logs use CRLF. Normalize only paired line endings;
    // a standalone CR must remain sanitized, not move the terminal cursor.
    let normalized = s.replace("\r\n", "\n");
    let mut chars = normalized.chars();
    let mut out: String = chars
        .by_ref()
        .take(200_000)
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                '�'
            } else {
                c
            }
        })
        .collect();
    if chars.next().is_some() {
        out.push_str(
            "\n[Display truncated: inspect the full proposal/report on disk before applying.]\n",
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_display_paths_drop_only_recognized_verbatim_prefixes() {
        for (raw, shown) in [
            (r"\\?\E:\目录\Rime\user", r"E:\目录\Rime\user"),
            (r"\\?\c:\", r"c:\"),
            (r"\\?\UNC\server\共享\user", r"\\server\共享\user"),
            (r"\\server\share\user", r"\\server\share\user"),
            (r"C:\normal\path", r"C:\normal\path"),
            ("/home/用户/rime", "/home/用户/rime"),
            ("relative/path", "relative/path"),
            (r"\\?\Volume{abc}\file", r"\\?\Volume{abc}\file"),
            (r"\\?\GLOBALROOT\Device\file", r"\\?\GLOBALROOT\Device\file"),
            (r"\\.\pipe\name", r"\\.\pipe\name"),
            (r"\\?\UNC\server", r"\\?\UNC\server"),
            (r"\\?\C:relative", r"\\?\C:relative"),
        ] {
            let path = std::path::PathBuf::from(raw);
            assert_eq!(display_path(&path), shown);
            assert_eq!(path, std::path::PathBuf::from(raw));
            assert_eq!(short_path(&path, 1000), shown);
        }
    }

    #[test]
    fn windows_logs_display_without_replacement_characters_at_line_ends() {
        let log = "Using schema_id: luna_pinyin\r\n\r\n中文候选 passed\r\n";
        assert_eq!(
            printable(log),
            "Using schema_id: luna_pinyin\n\n中文候选 passed\n"
        );
        assert_eq!(printable(&printable(log)), printable(log));
        assert_eq!(printable("line\n\ttext\n"), "line\n\ttext\n");
    }

    #[test]
    fn normalizing_windows_logs_preserves_control_character_safety_and_limit() {
        assert_eq!(printable("a\rb\x1b[2J\x08"), "a�b�[2J�");
        let long = format!("{}\r\nend", "a".repeat(200_000));
        let shown = printable(&long);
        assert!(shown.starts_with(&"a".repeat(200_000)));
        assert!(shown.contains("[Display truncated:"));
        assert!(!shown.contains('\r'));
    }
}
