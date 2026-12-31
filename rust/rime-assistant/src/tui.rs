use crate::i18n::text as t;
use crate::{
    ai::{self, AiOptions},
    conversation::Conversation,
    proposal::Proposal,
    testing,
    ui::{printable, Screen},
    workspace::{Workspace, WritebackPreview},
};
use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
};
use std::{
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

// Legacy terminals sometimes deliver pasted newlines as Enter keys instead of
// bracketed Event::Paste. Coalesce the text following Enter until a short quiet
// interval; never replay pasted Enter keys as send/permission actions.
fn legacy_paste(
    mut next: impl FnMut() -> Result<Option<Event>>,
    queued: &mut VecDeque<Event>,
) -> Result<Option<String>> {
    let mut text = String::from("\n");
    let mut found = false;
    while let Some(event) = next()? {
        let fragment = match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => continue,
            Event::Key(key)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                match key.code {
                    KeyCode::Enter => "\n".into(),
                    KeyCode::Tab => "\t".into(),
                    KeyCode::Char(c) if !c.is_control() => c.to_string(),
                    _ => {
                        queued.push_back(Event::Key(key));
                        break;
                    }
                }
            }
            Event::Paste(value) => value.replace("\r\n", "\n").replace('\r', "\n"),
            other => {
                queued.push_back(other);
                break;
            }
        };
        found = true;
        // Consume the entire burst even if oversized, so its remaining Enter
        // keys cannot escape into normal submission handling.
        if text.len() <= 16_384 {
            if text.len() + fragment.len() > 16_384 {
                text = " ".repeat(16_385);
            } else {
                text.push_str(&fragment);
            }
        }
    }
    Ok(found.then_some(text))
}

// Pre-wrap by terminal cells so rendering, folding, hit testing and the cursor
// all use the same coordinates, including CJK and multi-codepoint emoji.
fn wrap_cells(text: &str, width: u16) -> Vec<String> {
    let width = usize::from(width.max(1));
    let mut lines = vec![String::new()];
    let mut column = 0;
    let text = text.replace('\t', "    ");
    for grapheme in text.graphemes(true) {
        if grapheme == "\n" || grapheme == "\r\n" {
            lines.push(String::new());
            column = 0;
            continue;
        }
        let cells = Line::raw(grapheme).width();
        if column > 0 && column + cells > width {
            lines.push(String::new());
            column = 0;
        }
        // A wide glyph cannot be displayed in a one-cell viewport.
        if cells <= width {
            lines.last_mut().unwrap().push_str(grapheme);
            column += cells;
        }
    }
    lines
}

fn composer_lines(text: &str, width: u16) -> Vec<String> {
    let mut lines = wrap_cells(text, width);
    if Line::raw(lines.last().unwrap().as_str()).width() >= usize::from(width.max(1)) {
        lines.push(String::new());
    }
    lines
}

// Cursor offsets always lie on extended grapheme boundaries (not UTF-8 bytes
// or individual codepoints), so one arrow/delete treats an emoji as one glyph.
fn cursor_position(input: &str, cursor: usize, width: u16) -> (usize, usize) {
    let lines = composer_lines(&printable(&input[..cursor]), width);
    let mut row = lines.len() - 1;
    let mut column = Line::raw(lines.last().unwrap().as_str()).width();
    if let Some(next) = input[cursor..].graphemes(true).next() {
        let cells = Line::raw(printable(next).replace('\t', "    ")).width();
        if next != "\n"
            && next != "\r\n"
            && column > 0
            && column + cells > usize::from(width.max(1))
        {
            row += 1;
            column = 0;
        }
    }
    (row, column)
}

fn move_cursor(input: &str, cursor: &mut usize, code: KeyCode, width: u16) {
    let boundaries: Vec<_> = input
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain(std::iter::once(input.len()))
        .collect();
    let index = boundaries
        .iter()
        .position(|i| i == cursor)
        .unwrap_or(boundaries.len() - 1);
    *cursor = match code {
        KeyCode::Left => boundaries[index.saturating_sub(1)],
        KeyCode::Right => boundaries[(index + 1).min(boundaries.len() - 1)],
        KeyCode::Home => input[..*cursor].rfind('\n').map_or(0, |i| i + 1),
        KeyCode::End => input[*cursor..]
            .grapheme_indices(true)
            .find(|(_, glyph)| *glyph == "\n" || *glyph == "\r\n")
            .map_or(input.len(), |(i, _)| *cursor + i),
        KeyCode::Up | KeyCode::Down => {
            let (row, column) = cursor_position(input, *cursor, width);
            let Some(target) = (if code == KeyCode::Up {
                row.checked_sub(1)
            } else {
                Some(row + 1)
            }) else {
                return;
            };
            // Rows are monotonic. Locate just the target row before measuring
            // columns, rather than re-wrapping every prefix of a large paste.
            let start = boundaries
                .partition_point(|offset| cursor_position(input, *offset, width).0 < target);
            let end = boundaries
                .partition_point(|offset| cursor_position(input, *offset, width).0 <= target);
            boundaries[start..end]
                .iter()
                .copied()
                .min_by_key(|offset| cursor_position(input, *offset, width).1.abs_diff(column))
                .unwrap_or(*cursor)
        }
        _ => *cursor,
    };
}

fn insert_input(input: &mut String, cursor: &mut usize, text: &str) {
    input.insert_str(*cursor, text);
    let end = *cursor + text.len();
    // Insertions can join adjacent combining characters/ZWJ sequences.
    *cursor = input
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .find(|i| *i >= end)
        .unwrap_or(input.len());
}

fn delete_input(input: &mut String, cursor: &mut usize, backwards: bool) {
    let mut other = *cursor;
    move_cursor(
        input,
        &mut other,
        if backwards {
            KeyCode::Left
        } else {
            KeyCode::Right
        },
        1,
    );
    input.replace_range(other.min(*cursor)..other.max(*cursor), "");
    let offset = other.min(*cursor);
    *cursor = input
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain(std::iter::once(input.len()))
        .take_while(|i| *i <= offset)
        .last()
        .unwrap_or(0);
}

fn composer_style() -> Style {
    Style::default()
        .fg(Color::Rgb(235, 239, 245))
        .bg(Color::Rgb(30, 30, 30))
}

fn status_style() -> Style {
    Style::default().fg(Color::Gray).bg(Color::Reset)
}

fn provider_name(options: &AiOptions) -> String {
    let prefs = crate::preferences::config_path()
        .and_then(|path| crate::preferences::Preferences::load(&path).ok());
    if let Some(prefs) = prefs {
        if let Some(provider) = prefs.providers.iter().find(|provider| {
            Some(&provider.name) == prefs.selected_provider.as_ref()
                && provider.base_url == options.base_url
                && provider.api_key_env == options.api_key_env
        }) {
            return provider.name.clone();
        }
    }
    // Show only the host, never a URL's credentials, path or query parameters.
    reqwest::Url::parse(&options.base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| t("Custom API").into())
}

fn usage_status(last: Option<&(ai::Usage, Duration)>, total: &ai::Usage, width: u16) -> String {
    let number = |value: Option<u64>| value.map(|n| n.to_string()).unwrap_or_else(|| "—".into());
    let Some((usage, elapsed)) = last else {
        if width < 100 {
            return t("Total tokens ↑— ↓— · cache —").into();
        }
        return t("Total tokens ↑— ↓— · total — · cache — · reasoning — · Enter send · Alt+Enter newline · / menu").into();
    };
    if width < 100 {
        return crate::ui_format!(
            "Total ↑{} ↓{} · last ↑{} ↓{} · cache {} · {:.1}s",
            "累计 ↑{} ↓{} · 最近 ↑{} ↓{} · 缓存 {} · {:.1}秒",
            "累計 ↑{} ↓{} · 最近 ↑{} ↓{} · 快取 {} · {:.1}秒",
            number(total.input),
            number(total.output),
            number(usage.input),
            number(usage.output),
            number(total.cached),
            elapsed.as_secs_f64()
        );
    }
    crate::ui_format!(
        "Total tokens ↑{} ↓{} · total {} · cache {} · reasoning {} · last ↑{} ↓{} · {} calls · {:.1}s",
        "累计 token ↑{} ↓{} · 总计 {} · 缓存 {} · 推理 {} · 最近 ↑{} ↓{} · {} 次调用 · {:.1}秒",
        "累計 token ↑{} ↓{} · 總計 {} · 快取 {} · 推理 {} · 最近 ↑{} ↓{} · {} 次呼叫 · {:.1}秒",
        number(total.input),
        number(total.output),
        number(total.total),
        number(total.cached),
        number(total.reasoning),
        number(usage.input),
        number(usage.output),
        total.requests,
        elapsed.as_secs_f64()
    )
}

fn truncate_cells(text: &str, width: u16) -> String {
    let text = printable(text).replace(['\n', '\t'], " ");
    if Line::raw(&text).width() <= usize::from(width) {
        return text;
    }
    if width == 0 {
        return String::new();
    }
    let mut used = 0;
    let mut shortened = String::new();
    for grapheme in text.graphemes(true) {
        let cells = Line::raw(grapheme).width();
        if used + cells >= usize::from(width) {
            break;
        }
        shortened.push_str(grapheme);
        used += cells;
    }
    shortened.push('…');
    shortened
}

fn directory_status(paths: Option<(&Path, &Path)>, width: u16) -> [String; 2] {
    let tail = |path: &Path, width: u16| {
        let text = printable(&crate::ui::display_path(path)).replace(['\n', '\t'], " ");
        if Line::raw(&text).width() <= usize::from(width) {
            return text;
        }
        if width == 0 {
            return String::new();
        }
        let mut used = 1; // Leading ellipsis.
        let suffix: Vec<_> = text
            .graphemes(true)
            .rev()
            .take_while(|glyph| {
                used += Line::raw(*glyph).width();
                used <= usize::from(width)
            })
            .collect();
        format!("…{}", suffix.into_iter().rev().collect::<String>())
    };
    let row = |label: &str, path: Option<&Path>| {
        let value = path
            .map(|path| tail(path, width.saturating_sub(Line::raw(label).width() as u16)))
            .unwrap_or_else(|| t("not set").into());
        truncate_cells(&format!("{label}{value}"), width)
    };
    [
        row(t("User: "), paths.map(|p| p.0)),
        row(t("Shared: "), paths.map(|p| p.1)),
    ]
}

fn draw_composer(
    frame: &mut ratatui::Frame,
    area: Rect,
    input: &str,
    cursor: usize,
    provider: &str,
    model: Option<&str>,
    show_cursor: bool,
) {
    frame.render_widget(Block::default().style(composer_style()), area);
    // Keep full background-colored rows above and below the composer content
    // so input and metadata do not sit flush against adjacent panels.
    let top_padding = u16::from(area.height >= 4);
    let bottom_padding = u16::from(area.height >= 5);
    let editor_area = Rect::new(
        area.x + u16::from(area.width > 0),
        area.y + top_padding,
        area.width.saturating_sub(2),
        area.height
            .saturating_sub(1 + top_padding + bottom_padding)
            .min(2),
    );
    let lines = composer_lines(&printable(input), editor_area.width);
    let (cursor_row, cursor_column) = cursor_position(input, cursor, editor_area.width);
    let scroll = cursor_row.saturating_sub(usize::from(editor_area.height).saturating_sub(1));
    let cursor_x = cursor_column as u16;
    let cursor_y = cursor_row - scroll;
    if input.is_empty() {
        frame.render_widget(
            Paragraph::new(t("Message · Enter send · Alt+Enter newline"))
                .style(composer_style().fg(Color::Rgb(150, 165, 187))),
            editor_area,
        );
    } else {
        frame.render_widget(
            Paragraph::new(Text::from(
                lines.into_iter().map(Line::from).collect::<Vec<_>>(),
            ))
            .scroll((scroll.min(u16::MAX as usize) as u16, 0))
            .style(composer_style()),
            editor_area,
        );
    }
    if editor_area.width > 0 && editor_area.height > 0 && show_cursor {
        frame.set_cursor_position((
            editor_area.x + cursor_x.min(editor_area.width - 1),
            editor_area.y + cursor_y as u16,
        ));
    }
    if area.height > 0 {
        // Reserve space for both names, rather than letting a long provider hide
        // the model. Keep metadata on exactly one visual row.
        let available = editor_area.width.saturating_sub(20);
        let provider = truncate_cells(provider, available / 3);
        let model = truncate_cells(
            model.unwrap_or(t("/model to choose")),
            available.saturating_sub(Line::raw(&provider).width() as u16),
        );
        let metadata = format!("{}: {provider} · {}: {model}", t("Provider"), t("Model"));
        frame.render_widget(
            Paragraph::new(metadata).style(composer_style().fg(Color::Rgb(177, 194, 216))),
            Rect::new(
                editor_area.x,
                area.bottom() - 1 - bottom_padding,
                editor_area.width,
                1,
            ),
        );
    }
}

fn recall_input(
    input: &mut String,
    messages: &[ai::Message],
    position: &mut Option<usize>,
    older: bool,
) {
    if position.is_none() && (!input.is_empty() || !older) {
        return;
    }
    let history: Vec<_> = messages
        .iter()
        .filter(|m| m.role == "user" && !m.content.is_empty() && m.content.len() <= 16_384)
        .collect();
    if history.is_empty() {
        *position = None;
        return;
    }
    let index = position.unwrap_or(history.len()).min(history.len());
    let index = if older {
        index.saturating_sub(1)
    } else {
        (index + 1).min(history.len())
    };
    *input = history
        .get(index)
        .map(|m| m.content.clone())
        .unwrap_or_default();
    *position = (index < history.len()).then_some(index);
}

fn toggle_message(expanded: &mut HashSet<(usize, String)>, key: (usize, String)) {
    if !expanded.remove(&key) {
        expanded.insert(key);
    }
}

enum Pending {
    Apply,
    ApplyLive(WritebackPreview),
    Test(bool),
    Try,
    Clean,
    Clear,
    Restore { index: usize, checkpoint: String },
}

impl Pending {
    fn label(&self) -> &str {
        t(match self {
            Self::Apply => "Apply the displayed diff to the COPY? Enter apply · Esc keep proposal",
            Self::ApplyLive(_) => {
                "Write the reviewed COPY to LIVE user files (see test/restoration status above)? Enter apply · Esc cancel"
            }
            Self::Test(_) | Self::Try => {
                "Run trusted Lua/plugins with host permissions? Enter run · Esc cancel"
            }
            Self::Clean => {
                "Delete runs/ cache only? Draft and reports kept. Enter clear · Esc cancel"
            }
            Self::Clear => "Clear conversation, input history, token totals, rewind checkpoints and test cache? Current edits, proposals, tests and reports kept. Live files unchanged. Enter clear · Esc cancel",
            Self::Restore { .. } => "Rewind copied files and conversation to BEFORE this input? Live files NOT reverted. Rerun tests, or review /apply-live for a suite-less import snapshot restoration. Enter rewind · Esc cancel",
        })
    }
}

enum Completed {
    Console(crate::console::Console),
    Chat(ai::Reply),
    Applied(String),
    Tested {
        text: String,
        preview: Option<WritebackPreview>,
    },
    Restored {
        index: usize,
    },
    Cleared,
    Output(String),
}

type Operation = Box<dyn FnOnce() -> Result<Completed> + Send>;

fn cancel_llm_on_escape(key: KeyCode, active: &Option<ai::Cancellation>) -> bool {
    if key != KeyCode::Esc {
        return false;
    }
    if let Some(request) = active {
        request.cancel();
        return true;
    }
    false
}

fn finish_llm(
    result: Result<Completed>,
    active: &mut Option<ai::Cancellation>,
) -> Result<Completed> {
    if active.take().is_some_and(|request| request.is_cancelled()) {
        Ok(Completed::Output(
            t("LLM request cancelled. Current input draft kept.").into(),
        ))
    } else {
        result
    }
}

fn run_tests(
    ws: &Workspace,
    runtime: &std::path::Path,
    lua: Option<&std::path::Path>,
    baseline: bool,
    timeout: u64,
) -> Result<Completed> {
    let mut text = testing::run(ws, runtime, lua, baseline, timeout)?;
    let mut preview = None;
    if !baseline && testing::require_pass(ws).is_ok() {
        match ws.preview_apply_to_user() {
            Ok(value) => preview = Some(value),
            Err(e) => text.push_str(&format!("\nLive user files NOT written: {e:#}")),
        }
    }
    Ok(Completed::Tested { text, preview })
}

const COMMANDS: &[&str] = &[
    "/directories — set user/shared working directories",
    "/workspace — import/open copied resources",
    "/provider — connect or manage providers",
    "/model — choose provider/model",
    "/settings — API settings",
    "/language — choose interface language",
    "/diff — inspect changes",
    "/review — inspect saved proposal",
    "/apply — review then apply to copy",
    "/apply-live — apply verified changes to the live user directory",
    "/test — run acceptance tests",
    "/try — try the current copy in a floating Rime console",
    "/export — export accepted changes",
    "/clear — clear conversation, rewind history and test cache (keep edits)",
    "/clean-cache — delete disposable test copies",
    "/fold — expand/collapse the latest long message (Ctrl+O)",
    "/rewind — choose the latest input checkpoint to rewind",
    "/quit — exit",
];

fn command_matches(input: &str) -> Vec<&'static str> {
    if !input.starts_with('/') {
        return vec![];
    }
    COMMANDS
        .iter()
        .copied()
        .filter(|s| s.split_whitespace().next().unwrap().starts_with(input))
        .collect()
}

fn load_chat(ws: Option<&Workspace>) -> (Conversation, bool) {
    match ws.map(Conversation::load).transpose() {
        Ok(chat) => (chat.unwrap_or_default(), true),
        Err(e) => {
            let mut chat = Conversation::default();
            chat.push(
                "assistant",
                format!(
                    "Cannot restore conversation: {e:#}. The saved file will not be overwritten."
                ),
            );
            (chat, false)
        }
    }
}

fn require_workspace(ws: &Option<Arc<Workspace>>) -> Result<Arc<Workspace>> {
    ws.clone().context(t("User/shared working directories are not set. Use /directories to select them; ordinary conversation does not require files."))
}

pub fn run(
    terminal: &mut Screen,
    ws: Option<Workspace>,
    mut runtime: PathBuf,
    lua: Option<PathBuf>,
    mut options: AiOptions,
    timeout: u64,
    notice: Option<String>,
) -> Result<()> {
    let prefs = crate::preferences::config_path()
        .map(|path| crate::preferences::Preferences::load(&path))
        .transpose();
    if let Ok(Some(prefs)) = prefs {
        crate::i18n::set(prefs.language);
    }
    let mut ws = ws.map(Arc::new);
    let (mut chat, mut save_enabled) = load_chat(ws.as_deref());
    if let Some(notice) = notice {
        chat.push("assistant", notice);
    }
    let (tx, rx) = mpsc::channel::<Result<Completed>>();
    let mut busy = false;
    let mut active_request: Option<ai::Cancellation> = None;
    let mut queued_events = VecDeque::new();
    let mut paste_mode = false;
    let mut input = String::new();
    let mut cursor = 0;
    let mut history_position = None;
    let mut draft = None;
    let mut pending: Option<Pending> = None;
    let mut scroll_back = 0u16;
    let mut sessions = crate::providers::Sessions::default();
    let mut command_choice = 0usize;
    let mut expanded_messages: HashSet<(usize, String)> = HashSet::new();
    let mut fold_targets = Vec::new();
    let mut fold_hits = Vec::new();
    let mut fold_anchor: Option<((usize, String), usize)> = None;
    let mut message_hits: Vec<(usize, usize)> = Vec::new();
    let mut permission_hits: Vec<(Rect, bool)> = Vec::new();
    let mut message_menu: Option<usize> = None;
    let mut menu_choice = 0usize;
    let mut menu_rect = Rect::default();
    let mut started = Instant::now();
    let mut provider = provider_name(&options);
    let mut last_usage = None;
    let mut total_usage = ai::Usage::default();
    let mut console: Option<crate::console::Console> = None;
    loop {
        if let Some(active) = console.as_mut() {
            let size = terminal.size()?;
            let view = crate::console::viewport(Rect::new(0, 0, size.width, size.height));
            let ended = match active
                .resize(view.width, view.height)
                .and_then(|_| active.poll())
            {
                Ok(Some(status)) => Some(if status.success() {
                    t("Trial console finished. Live files and working copy unchanged.").to_string()
                } else {
                    format!("Console exited: {status}\n{}", active.text())
                }),
                Ok(None) => None,
                Err(e) => Some(format!("Console error: {e:#}\n{}", active.text())),
            };
            if let Some(message) = ended {
                let result = console.take().unwrap().finish();
                chat.push_output(message);
                if let Err(e) = result {
                    chat.push("assistant", format!("Console cleanup: {e:#}"));
                }
                if save_enabled {
                    if let Some(ws) = &ws {
                        if let Err(e) = chat.save(ws) {
                            save_enabled = false;
                            chat.push(
                                "assistant",
                                format!("Conversation could not be saved: {e:#}"),
                            );
                        }
                    }
                }
            }
        }
        if let Ok(result) = rx.try_recv() {
            busy = false;
            // Do not accept a late reply/proposal permission after Esc. Keep busy
            // until the worker exits so an old completion cannot clear a new job.
            let llm = active_request.is_some();
            let result = finish_llm(result, &mut active_request);
            match result {
                Ok(Completed::Console(active)) => {
                    console = Some(active);
                }
                Ok(Completed::Chat(reply)) => {
                    let elapsed = started.elapsed();
                    total_usage.merge(&reply.usage);
                    last_usage = Some((reply.usage, elapsed));
                    chat.push("assistant", reply.text);
                    if reply.proposal {
                        pending = Some(Pending::Apply);
                    }
                }
                Ok(Completed::Applied(text)) => {
                    chat.push_output(text);
                    pending = Some(Pending::Test(false));
                }
                Ok(Completed::Tested { text, preview }) => {
                    chat.push_output(text);
                    if let Some(preview) = preview {
                        chat.push_output(preview.text.clone());
                        pending = Some(Pending::ApplyLive(preview));
                    }
                }
                Ok(Completed::Restored { index }) => {
                    input = chat
                        .messages
                        .get(index)
                        .map(|m| m.content.clone())
                        .unwrap_or_default();
                    cursor = input.len();
                    chat.messages.truncate(index);
                    chat.push("assistant", t("Rewound copied files and conversation. Original input is back in the composer. Live user files were NOT reverted. Rerun /test before /apply-live; if this is the exact import snapshot without suite.json, /apply-live instead offers an explicitly untested snapshot restoration. The previous draft is retained as a checkpoint.").into());
                    history_position = None;
                    expanded_messages.clear();
                }
                Ok(Completed::Cleared) => {
                    chat = Conversation::default();
                    chat.push("assistant", t("History, token totals and test cache cleared. Current edits, proposals, acceptance tests and reports kept. Live files unchanged.").into());
                    input.clear();
                    cursor = 0;
                    draft = None;
                    history_position = None;
                    pending = None;
                    expanded_messages.clear();
                    fold_anchor = None;
                    message_menu = None;
                    menu_choice = 0;
                    command_choice = 0;
                    last_usage = None;
                    total_usage = ai::Usage::default();
                    save_enabled = true;
                }
                Ok(Completed::Output(text)) if llm => chat.push("assistant", text),
                Ok(Completed::Output(text)) => chat.push_output(text),
                Err(e) => {
                    let text = crate::ui_format!("Error: {e:#}", "错误：{e:#}", "錯誤：{e:#}");
                    if llm {
                        chat.push("assistant", text);
                    } else {
                        chat.push_output(text);
                    }
                }
            }
            scroll_back = 0;
            if save_enabled {
                if let Some(ws) = &ws {
                    if let Err(e) = chat.save(ws) {
                        save_enabled = false;
                        chat.push(
                            "assistant",
                            crate::ui_format!(
                                "Conversation could not be saved: {e:#}",
                                "无法保存对话：{e:#}",
                                "無法儲存對話：{e:#}"
                            ),
                        );
                    }
                }
            }
        }
        let transcript = if chat.messages.is_empty() {
            t("Tell me what you want to do with Rime.\n\n/directories  set user/shared working directories\n/provider     connect an API provider\n/model        choose a model\n/language     choose interface language\n\nType a message and press Enter to send to the selected API. Available files may be included.\nWork on copies; writing live files requires separate confirmation.").into()
        } else {
            chat.text()
        };
        expanded_messages.retain(|(index, body)| {
            chat.messages
                .get(*index)
                .is_some_and(|message| message.content == *body)
        });
        fold_targets.clear();
        fold_hits.clear();
        message_hits.clear();
        permission_hits.clear();
        terminal.draw(|frame| {
            let areas = Layout::vertical([
                Constraint::Length(2),
                Constraint::Min(3),
                Constraint::Length(5),
                Constraint::Length(1),
            ])
            .split(frame.area());
            let location = directory_status(
                ws.as_ref().map(|ws| {
                    (
                        ws.manifest.source_user.as_path(),
                        ws.manifest.source_shared.as_path(),
                    )
                }),
                areas[0].width,
            );
            frame.render_widget(
                Paragraph::new(Text::from(
                    location.into_iter().map(Line::from).collect::<Vec<_>>(),
                ))
                .style(status_style()),
                areas[0],
            );
            let width = areas[1].width;
            let mut message_lines = if chat.messages.is_empty() {
                wrap_cells(&printable(&transcript), width)
                    .into_iter()
                    .map(Line::from)
                    .collect::<Vec<_>>()
            } else {
                let mut rendered = Vec::new();
                for (index, (user, body)) in chat.lines().into_iter().enumerate() {
                    let marker = if user { t("You") } else { t("Assistant") };
                    let output = !user && chat.messages[index].command_output;
                    let background = if output {
                        crate::render::output_style()
                    } else {
                        crate::render::message_style(user)
                    };
                    let style = background
                        .fg(crate::render::role_color(user))
                        .add_modifier(Modifier::BOLD);
                    let inner_width = if user { width.saturating_sub(2) } else { width };
                    let all = if output {
                        crate::render::output_lines(&body, inner_width)
                    } else {
                        crate::render::message_lines(&body, inner_width, user)
                    }
                    .into_iter()
                    .map(|line| crate::render::role_bar(line, width, user))
                    .collect::<Vec<_>>();
                    let long = all.len() > 12;
                    let key = (index, body);
                    let folded = long && !expanded_messages.contains(&key);
                    let actionable = user && chat.messages[index].checkpoint.is_some();
                    if actionable {
                        message_hits.push((rendered.len(), index));
                    }
                    let mut heading = if long {
                        fold_targets.push(key.clone());
                        fold_hits.push((rendered.len(), key));
                        crate::ui_format!(
                            "{} {marker} · {} · click / Ctrl+O",
                            "{} {marker} · {} · 点击 / Ctrl+O",
                            "{} {marker} · {} · 點選 / Ctrl+O",
                            if folded { "▶" } else { "▼" },
                            if folded { t("expand") } else { t("collapse") }
                        )
                    } else {
                        marker.into()
                    };
                    if actionable {
                        heading.push_str(t(" · actions / rewind"));
                    }
                    rendered.extend(wrap_cells(&heading, inner_width).into_iter().map(|line| {
                        crate::render::role_bar(
                            crate::render::padded(
                                Line::from(Span::styled(line, style)),
                                inner_width,
                                background,
                            ),
                            width,
                            user,
                        )
                    }));
                    let visible = if folded { &all[..6] } else { &all[..] };
                    rendered.extend(visible.iter().cloned());
                    if folded {
                        rendered.extend(
                            wrap_cells(
                                &crate::ui_format!(
                                    "  … {} more lines",
                                    "  … 还有 {} 行",
                                    "  … 還有 {} 行",
                                    all.len() - 6
                                ),
                                inner_width,
                            )
                            .into_iter()
                            .map(|line| {
                                crate::render::role_bar(
                                    crate::render::padded(
                                        Line::from(line),
                                        inner_width,
                                        background,
                                    ),
                                    width,
                                    user,
                                )
                            }),
                        );
                    }
                    rendered.push(Line::from(""));
                }
                rendered
            };
            if busy {
                let tick = (started.elapsed().as_millis() / 100) as usize;
                message_lines.push(Line::styled(
                    crate::ui_format!(
                        "{} Assistant · working…",
                        "{} 助手 · 处理中…",
                        "{} 助理 · 處理中…",
                        SPINNER[tick % SPINNER.len()]
                    ),
                    Style::default().fg(crate::render::role_color(false)),
                ));
                if let Some(request) = &active_request {
                    message_lines.push(Line::raw(t(if request.is_cancelled() {
                        "Cancelling LLM request…"
                    } else {
                        "Esc cancel LLM request"
                    })));
                }
            }
            let mut action_rows = Vec::new();
            if let Some(permission) = &pending {
                let style = Style::default()
                    .fg(Color::Yellow)
                    .bg(Color::Rgb(42, 37, 24));
                message_lines.push(Line::raw(""));
                message_lines.push(crate::render::padded(
                    Line::styled(
                        t("▌ Confirmation required"),
                        style.add_modifier(Modifier::BOLD),
                    ),
                    width,
                    style,
                ));
                for line in wrap_cells(permission.label(), width.saturating_sub(2)) {
                    message_lines.push(crate::render::padded(
                        Line::styled(format!("  {line}"), style),
                        width,
                        style,
                    ));
                }
                let confirm = t("[ Confirm ]");
                let cancel = t("[ Cancel ]");
                let confirm_width = Line::raw(confirm).width() as u16;
                let cancel_width = Line::raw(cancel).width() as u16;
                let cancel_x = confirm_width + 2;
                let button_style = style.add_modifier(Modifier::BOLD);
                if width >= cancel_x + cancel_width {
                    action_rows.push((message_lines.len(), 0, true, confirm_width));
                    action_rows.push((message_lines.len(), cancel_x, false, cancel_width));
                    message_lines.push(crate::render::padded(
                        Line::styled(format!("{confirm}  {cancel}"), button_style),
                        width,
                        style,
                    ));
                } else {
                    for (label, approve) in [(confirm, true), (cancel, false)] {
                        action_rows.push((
                            message_lines.len(),
                            0,
                            approve,
                            Line::raw(label).width() as u16,
                        ));
                        message_lines.push(crate::render::padded(
                            Line::styled(label, button_style),
                            width,
                            style,
                        ));
                    }
                }
            }
            let output = Paragraph::new(Text::from(message_lines));
            let lines = output.line_count(width).min(u16::MAX as usize) as u16;
            let height = areas[1].height;
            let bottom = lines.saturating_sub(height);
            if let Some((key, screen_row)) = fold_anchor.take() {
                if let Some((row, _)) = fold_hits.iter().find(|(_, candidate)| *candidate == key) {
                    let viewport_row = screen_row.saturating_sub(usize::from(areas[1].y));
                    let anchored_offset =
                        row.saturating_sub(viewport_row).min(usize::from(bottom)) as u16;
                    scroll_back = bottom.saturating_sub(anchored_offset);
                }
            }
            scroll_back = scroll_back.min(bottom);
            let offset = bottom.saturating_sub(scroll_back);
            fold_hits.retain_mut(|(row, _)| {
                let visible = *row >= usize::from(offset) && *row < usize::from(offset + height);
                if visible {
                    *row = usize::from(areas[1].y) + *row - usize::from(offset);
                }
                visible
            });
            message_hits.retain_mut(|(row, _)| {
                let visible = *row >= usize::from(offset) && *row < usize::from(offset + height);
                if visible {
                    *row = usize::from(areas[1].y) + *row - usize::from(offset);
                }
                visible
            });
            for (row, x, approve, button_width) in action_rows {
                if row >= usize::from(offset) && row < usize::from(offset + height) {
                    permission_hits.push((
                        Rect::new(
                            areas[1].x + x,
                            areas[1].y + row as u16 - offset,
                            button_width.min(width.saturating_sub(x)),
                            1,
                        ),
                        approve,
                    ));
                }
            }
            frame.render_widget(output.scroll((offset, 0)), areas[1]);
            draw_composer(
                frame,
                areas[2],
                &input,
                cursor,
                &provider,
                options.model.as_deref(),
                message_menu.is_none() && console.is_none(),
            );
            if paste_mode && areas[2].height > 0 {
                frame.render_widget(
                    Paragraph::new(t("Paste mode · Enter newline · Ctrl+S send · Ctrl+P exit"))
                        .style(composer_style()),
                    Rect::new(
                        areas[2].x,
                        areas[2].bottom() - 1 - u16::from(areas[2].height >= 5),
                        areas[2].width,
                        1,
                    ),
                );
            }
            frame.render_widget(
                Paragraph::new(usage_status(
                    last_usage.as_ref(),
                    &total_usage,
                    areas[3].width,
                ))
                .style(status_style()),
                areas[3],
            );
            let commands = command_matches(&input);
            if !busy && pending.is_none() && message_menu.is_none() && !commands.is_empty() {
                let height = (commands.len() as u16 + 2).min(8).min(areas[1].height);
                let popup = Rect::new(
                    areas[1].x,
                    areas[1].bottom().saturating_sub(height),
                    areas[1].width,
                    height,
                );
                let mut state = ListState::default()
                    .with_selected(Some(command_choice.min(commands.len() - 1)));
                fold_hits.retain(|(row, _)| {
                    *row < usize::from(popup.y) || *row >= usize::from(popup.bottom())
                });
                message_hits.retain(|(row, _)| {
                    *row < usize::from(popup.y) || *row >= usize::from(popup.bottom())
                });
                frame.render_widget(Clear, popup);
                frame.render_stateful_widget(
                    List::new(
                        commands
                            .into_iter()
                            .map(|command| ListItem::new(t(command))),
                    )
                    .highlight_style(Style::default().fg(Color::Cyan))
                    .highlight_symbol("> ")
                    .block(
                        Block::default()
                            .borders(Borders::ALL)
                            .title(t("Commands · ↑↓ / Tab / Enter")),
                    ),
                    popup,
                    &mut state,
                );
            }
            if message_menu.is_some() {
                let width = frame.area().width.min(64);
                let height = frame.area().height.min(5);
                menu_rect = Rect::new(
                    (frame.area().width - width) / 2,
                    (frame.area().height - height) / 2,
                    width,
                    height,
                );
                frame.render_widget(Clear, menu_rect);
                frame.render_stateful_widget(
                    List::new([t("Rewind to BEFORE this input (copy only)"), t("Cancel")])
                        .highlight_style(
                            Style::default()
                                .fg(Color::Cyan)
                                .add_modifier(Modifier::BOLD),
                        )
                        .highlight_symbol("> ")
                        .block(
                            Block::default()
                                .borders(Borders::ALL)
                                .title(t("Message actions · Enter select · Esc close")),
                        ),
                    menu_rect,
                    &mut ListState::default().with_selected(Some(menu_choice)),
                );
            }
            if let Some(active) = &console {
                active.render(frame);
            }
        })?;
        if queued_events.is_empty() && !event::poll(Duration::from_millis(100))? {
            continue;
        }
        let mut event = match queued_events.pop_front() {
            Some(event) => event,
            None => event::read()?,
        };
        if console.is_none() && crate::ui::suspend(&event, terminal)? {
            continue;
        }
        if let Some(active) = console.as_mut() {
            if crate::console::close_key(&event) {
                if let Err(e) = console.take().unwrap().finish() {
                    chat.push("assistant", format!("Console cleanup: {e:#}"));
                }
                continue;
            }
            if let Err(e) = active.handle_event(&event) {
                chat.push("assistant", format!("Console: {e:#}"));
                if let Err(e) = console.take().unwrap().finish() {
                    chat.push("assistant", format!("Console cleanup: {e:#}"));
                }
            }
            continue;
        }
        let mut permission_click = false;
        if let Event::Paste(text) = &event {
            if message_menu.is_none() {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                if input.len() + text.len() <= 16_384 {
                    history_position = None;
                    insert_input(&mut input, &mut cursor, &text);
                } else {
                    chat.push(
                        "assistant",
                        t("Pasted text exceeds the 16 KB input limit; paste was not inserted.")
                            .into(),
                    );
                }
            }
            continue;
        }
        if let Event::Mouse(mouse) = &event {
            let mut clicked_permission = None;
            match mouse.kind {
                crossterm::event::MouseEventKind::ScrollUp => {
                    scroll_back = scroll_back.saturating_add(5)
                }
                crossterm::event::MouseEventKind::ScrollDown => {
                    scroll_back = scroll_back.saturating_sub(5)
                }
                crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left) => {
                    let point = ratatui::layout::Position::new(mouse.column, mouse.row);
                    if message_menu.is_some() {
                        if menu_rect.contains(point)
                            && mouse.row > menu_rect.y
                            && mouse.row <= menu_rect.y + 2
                        {
                            menu_choice = usize::from(mouse.row - menu_rect.y - 1);
                            event = Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                            // Process the selected popup action in the key handler below.
                            clicked_permission = Some(None);
                        } else {
                            message_menu = None;
                        }
                    } else if !busy && permission_hits.iter().any(|(rect, _)| rect.contains(point))
                    {
                        let approve = permission_hits
                            .iter()
                            .find(|(rect, _)| rect.contains(point))
                            .unwrap()
                            .1;
                        clicked_permission = Some(Some(approve));
                    } else if !busy
                        && message_hits
                            .iter()
                            .any(|(row, _)| *row == usize::from(mouse.row))
                    {
                        message_menu = message_hits
                            .iter()
                            .find(|(row, _)| *row == usize::from(mouse.row))
                            .map(|(_, index)| *index);
                        menu_choice = 0;
                    } else if let Some((_, key)) = fold_hits
                        .iter()
                        .find(|(row, _)| *row == usize::from(mouse.row))
                    {
                        fold_anchor = Some((key.clone(), usize::from(mouse.row)));
                        toggle_message(&mut expanded_messages, key.clone());
                    }
                }
                _ => {}
            }
            match clicked_permission {
                Some(Some(approve)) => {
                    permission_click = true;
                    event = Event::Key(KeyEvent::new(
                        if approve {
                            KeyCode::Enter
                        } else {
                            KeyCode::Esc
                        },
                        KeyModifiers::NONE,
                    ));
                }
                Some(None) => {}
                None => continue,
            }
        }
        let Event::Key(mut key) = event else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        // Holding Enter must not submit a draft and then confirm a permission.
        if key.kind == KeyEventKind::Repeat && key.code == KeyCode::Enter {
            continue;
        }
        // Esc cancels only LLM work, before any clear-input or permission action.
        if cancel_llm_on_escape(key.code, &active_request) {
            continue;
        }
        if message_menu.is_none()
            && key.code == KeyCode::Char('p')
            && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            paste_mode = !paste_mode;
            continue;
        }
        let explicit_send =
            key.code == KeyCode::Char('s') && key.modifiers.contains(KeyModifiers::CONTROL);
        if explicit_send && message_menu.is_none() {
            key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        }
        if message_menu.is_none()
            && key.code == KeyCode::Enter
            && !explicit_send
            && !key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SHIFT)
        {
            let text = if paste_mode {
                Some("\n".into())
            } else {
                legacy_paste(
                    || {
                        if event::poll(Duration::from_millis(50))? {
                            Ok(Some(event::read()?))
                        } else {
                            Ok(None)
                        }
                    },
                    &mut queued_events,
                )?
            };
            if let Some(text) = text {
                if input.len() + text.len() <= 16_384 {
                    history_position = None;
                    insert_input(&mut input, &mut cursor, &text);
                } else {
                    chat.push(
                        "assistant",
                        t("Pasted text exceeds the 16 KB input limit; paste was not inserted.")
                            .into(),
                    );
                }
                continue;
            }
        }
        if let Some(index) = message_menu {
            match key.code {
                KeyCode::Up | KeyCode::Down => menu_choice = 1 - menu_choice,
                KeyCode::Esc => message_menu = None,
                KeyCode::Enter => {
                    if menu_choice == 0 {
                        if let Some(checkpoint) =
                            chat.messages.get(index).and_then(|m| m.checkpoint.clone())
                        {
                            pending = Some(Pending::Restore { index, checkpoint });
                            scroll_back = 0;
                        }
                    }
                    message_menu = None;
                }
                _ => {}
            }
            continue;
        }
        if pending.is_none()
            && (input.is_empty() || (history_position.is_some() && !input.contains('\n')))
            && matches!(key.code, KeyCode::Up | KeyCode::Down)
        {
            recall_input(
                &mut input,
                &chat.messages,
                &mut history_position,
                key.code == KeyCode::Up,
            );
            cursor = input.len();
            continue;
        }
        let commands = command_matches(&input);
        if !busy && pending.is_none() && !commands.is_empty() {
            match key.code {
                KeyCode::Down => {
                    command_choice = (command_choice + 1).min(commands.len() - 1);
                    continue;
                }
                KeyCode::Up => {
                    command_choice = command_choice.saturating_sub(1);
                    continue;
                }
                KeyCode::Tab => {
                    input = commands[command_choice.min(commands.len() - 1)]
                        .split_whitespace()
                        .next()
                        .unwrap()
                        .into();
                    cursor = input.len();
                    continue;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Char('o') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some((row, key)) = fold_hits.last() {
                    fold_anchor = Some((key.clone(), *row));
                }
                if let Some(key) = fold_hits
                    .last()
                    .map(|(_, key)| key)
                    .or_else(|| fold_targets.last())
                {
                    toggle_message(&mut expanded_messages, key.clone());
                }
                continue;
            }
            KeyCode::PageUp => {
                scroll_back = scroll_back.saturating_add(10);
                continue;
            }
            KeyCode::PageDown => {
                scroll_back = scroll_back.saturating_sub(10);
                continue;
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if !busy {
                    break;
                }
                continue;
            }
            _ => {}
        }
        let mut operation: Option<Operation> = None;
        if pending.is_some()
            && (permission_click
                || matches!(key.code, KeyCode::Esc)
                || (key.code == KeyCode::Enter && input.is_empty()))
        {
            match key.code {
                KeyCode::Esc => {
                    pending = None;
                    continue;
                }
                KeyCode::Enter if !busy => match pending.take().unwrap() {
                    Pending::Clear => {
                        let ws = ws.clone();
                        operation = Some(Box::new(move || {
                            if let Some(ws) = ws {
                                ws.clear_history()?;
                            }
                            Ok(Completed::Cleared)
                        }));
                    }
                    Pending::Restore { index, checkpoint } => match require_workspace(&ws) {
                        Ok(ws) => {
                            operation = Some(Box::new(move || {
                                crate::checkpoints::restore(&ws, &checkpoint)?;
                                Ok(Completed::Restored { index })
                            }))
                        }
                        Err(e) => chat.push("assistant", e.to_string()),
                    },
                    Pending::Apply => match require_workspace(&ws) {
                        Ok(ws) => {
                            operation = Some(Box::new(move || {
                                Proposal::load(&ws)?.apply(&ws)?;
                                Ok(Completed::Applied(t("Changes applied to work/user only. Original sources are unchanged. Run acceptance tests now?").into()))
                            }))
                        }
                        Err(e) => chat.push("assistant", e.to_string()),
                    },
                    Pending::ApplyLive(preview) => match require_workspace(&ws) {
                        Ok(ws) => {
                            operation = Some(Box::new(move || {
                                Ok(Completed::Output(ws.apply_to_user(&preview)?))
                            }))
                        }
                        Err(e) => chat.push("assistant", e.to_string()),
                    },
                    Pending::Test(baseline) => match require_workspace(&ws) {
                        Ok(ws) => {
                            let (runtime, lua) = (runtime.clone(), lua.clone());
                            operation = Some(Box::new(move || {
                                run_tests(&ws, &runtime, lua.as_deref(), baseline, timeout)
                            }));
                        }
                        Err(e) => chat.push("assistant", e.to_string()),
                    },
                    Pending::Try => match require_workspace(&ws) {
                        Ok(ws) => {
                            let (runtime, lua) = (runtime.clone(), lua.clone());
                            let size = terminal.size()?;
                            let view =
                                crate::console::viewport(Rect::new(0, 0, size.width, size.height));
                            operation = Some(Box::new(move || {
                                Ok(Completed::Console(crate::console::Console::start(
                                    &ws,
                                    &runtime,
                                    lua.as_deref(),
                                    view.width,
                                    view.height,
                                )?))
                            }));
                        }
                        Err(e) => chat.push("assistant", e.to_string()),
                    },
                    Pending::Clean => match require_workspace(&ws) {
                        Ok(ws) => {
                            operation =
                                Some(Box::new(move || Ok(Completed::Output(ws.clear_cache()?))))
                        }
                        Err(e) => chat.push("assistant", e.to_string()),
                    },
                },
                _ => continue,
            }
        } else {
            match key.code {
                KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Home
                | KeyCode::End => {
                    history_position = None;
                    let width = terminal.size()?.width.saturating_sub(2);
                    move_cursor(&input, &mut cursor, key.code, width);
                    continue;
                }
                KeyCode::Enter
                    if key
                        .modifiers
                        .intersects(KeyModifiers::ALT | KeyModifiers::SHIFT)
                        && input.len() < 16_384 =>
                {
                    history_position = None;
                    insert_input(&mut input, &mut cursor, "\n");
                    continue;
                }
                KeyCode::Backspace | KeyCode::Delete => {
                    history_position = None;
                    delete_input(&mut input, &mut cursor, key.code == KeyCode::Backspace);
                    command_choice = 0;
                    continue;
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    history_position = None;
                    input.clear();
                    cursor = 0;
                    continue;
                }
                KeyCode::Esc => {
                    history_position = None;
                    input.clear();
                    cursor = 0;
                    continue;
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !c.is_control()
                        && input.len() + c.len_utf8() <= 16_384 =>
                {
                    history_position = None;
                    insert_input(&mut input, &mut cursor, c.encode_utf8(&mut [0; 4]));
                    command_choice = 0;
                    continue;
                }
                KeyCode::Enter if !busy && !input.trim().is_empty() => {}
                _ => continue,
            }
            history_position = None;
            // A newly submitted message supersedes an unanswered permission card.
            pending = None;
            if input.starts_with('/') {
                let mut command = std::mem::take(&mut input);
                cursor = 0;
                if command == "/help" {
                    input = "/".into();
                    cursor = input.len();
                    continue;
                }
                let matches = command_matches(&command);
                if !matches.is_empty()
                    && !matches
                        .iter()
                        .any(|s| s.split_whitespace().next() == Some(command.as_str()))
                {
                    command = matches[command_choice.min(matches.len() - 1)]
                        .split_whitespace()
                        .next()
                        .unwrap()
                        .into();
                }
                command_choice = 0;
                // Workflow commands are user inputs too: keep their output attributable
                // and make them available to Up/Down recall, including after restart.
                // Pure view/navigation controls must not change the transcript.
                if !matches!(command.trim(), "/quit" | "/fold" | "/rewind" | "/language") {
                    chat.push("user", command.trim().to_owned());
                }
                match command.trim() {
                    "/quit" => break,
                    "/language" => {
                        if let Err(e) = crate::i18n::choose(terminal) {
                            chat.push("assistant", crate::ui_format!("Language settings: {e:#}", "语言设置：{e:#}", "語言設定：{e:#}"));
                        }
                        terminal.clear()?;
                    }
                    "/clear" => pending = Some(Pending::Clear),
                    "/provider" | "/providers" | "/model" | "/models" => {
                        match crate::providers::manage(
                            terminal,
                            &mut options,
                            &mut sessions,
                            matches!(command.trim(), "/model" | "/models"),
                        ) {
                            Ok(true) => chat.push(
                                "assistant",
                                crate::ui_format!(
                                    "Model selected: {}\nAPI: {}", "已选择模型：{}\nAPI：{}", "已選擇模型：{}\nAPI：{}",
                                    options.model.as_deref().unwrap_or("none"),
                                    options.base_url
                                ),
                            ),
                            Ok(false) => {}
                            Err(e) => chat.push("assistant", crate::ui_format!("Provider settings: {e:#}", "供应商设置：{e:#}", "供應商設定：{e:#}")),
                        }
                        if options.model.is_some() {
                            if let Some(saved) = draft.take() {
                                input = saved;
                                cursor = input.len();
                            }
                        }
                        provider = provider_name(&options);
                        terminal.clear()?;
                    }
                    "/settings" => {
                        match crate::setup::settings(terminal, &options) {
                            Ok(Some(updated)) => {
                                options = updated;
                                chat.push(
                                    "assistant",
                                    t("API settings updated. Key is saved in local settings.json (not in the workspace).").into(),
                                );
                                if options.model.is_some() {
                                    if let Some(saved) = draft.take() {
                                        input = saved;
                                        cursor = input.len();
                                    }
                                }
                            }
                            Ok(None) => {}
                            Err(e) => chat.push("assistant", crate::ui_format!("API settings: {e:#}", "API 设置：{e:#}", "API 設定：{e:#}")),
                        }
                        provider = provider_name(&options);
                        terminal.clear()?;
                    }
                    "/fold" => {
                        if let Some(key) = fold_targets.last() {
                            toggle_message(&mut expanded_messages, key.clone());
                        }
                    }
                    "/rewind" => {
                        message_menu = chat.messages.iter().rposition(|m| m.role == "user" && m.checkpoint.is_some());
                        menu_choice = 0;
                        if message_menu.is_none() {
                            chat.push("assistant", t("No rewind checkpoint is available. Checkpoints are created for new inputs with a workspace; older messages cannot be reconstructed safely.").into());
                        }
                    }
                    "/workspace" | "/directories" => {
                        if save_enabled {
                            if let Some(active) = &ws {
                                if let Err(e) = chat.save(active) {
                                    chat.push(
                                        "assistant",
                                        format!("Could not save current conversation: {e:#}"),
                                    );
                                    continue;
                                }
                            }
                        }
                        let old = ws.take().map(|ws| ws.root.clone());
                        match crate::setup::configure(
                            terminal,
                            old.clone(),
                            runtime.clone(),
                            options.clone(),
                            command.trim() == "/directories",
                        ) {
                            Ok(Some(launch)) => {
                                let same = old.as_ref() == Some(&launch.workspace.root);
                                ws = Some(Arc::new(launch.workspace));
                                runtime = launch.runtime;
                                options = launch.options;
                                if !same {
                                    let (restored, enabled) = load_chat(ws.as_deref());
                                    if old.is_some() || !restored.messages.is_empty() {
                                        chat = restored;
                                        expanded_messages.clear();
                                    }
                                    save_enabled = enabled;
                                }
                                let active = ws.as_ref().unwrap();
                                chat.push("assistant", crate::ui_format!("Resources ready.\nUser: {}\nShared: {}\nWorking on a copied snapshot. Originals are unchanged.\nChanging directories creates a separate workspace and keeps the previous draft.", "资源已就绪。\n用户目录：{}\n共享目录：{}\n正在使用快照副本，原目录未改动。\n更换目录会创建独立工作区，保留之前的草稿。", "資源已就緒。\n使用者目錄：{}\n共用目錄：{}\n正在使用快照副本，原目錄未改動。\n更換目錄會建立獨立工作區，保留先前的草稿。", crate::ui::display_path(&active.manifest.source_user), crate::ui::display_path(&active.manifest.source_shared)));
                                if let Some(notice) = launch.notice {
                                    chat.push("assistant", notice);
                                }
                            }
                            result => {
                                if let Some(root) = old {
                                    ws = Some(Arc::new(Workspace::open(&root)?));
                                }
                                if let Err(e) = result {
                                    chat.push("assistant", format!("Resources: {e:#}"));
                                }
                            }
                        }
                        provider = provider_name(&options);
                        terminal.clear()?;
                    }
                    "/diff" | "/review" | "/apply" | "/apply-live" | "/test" | "/try"
                    | "/export" | "/clean-cache" => {
                        match require_workspace(&ws) {
                            Err(e) => chat.push("assistant", e.to_string()),
                            Ok(ws) => match command.trim() {
                                "/diff" => {
                                    operation = Some(Box::new(move || {
                                        let diff = ws.diff()?;
                                        Ok(Completed::Output(if diff.is_empty() {
                                            t("No changes to copied resources.").into()
                                        } else {
                                            diff
                                        }))
                                    }))
                                }
                                 "/apply-live" => match ws.preview_apply_to_user() {
                                     Ok(preview) => {
                                          chat.push_output(preview.text.clone());
                                          pending = Some(Pending::ApplyLive(preview));
                                     }
                                      Err(e) => chat.push("assistant", crate::ui_format!("Write-back NOT performed; live user files unchanged: {e:#}", "未执行写回，真实用户文件未改动：{e:#}", "未執行寫回，實際使用者檔案未改動：{e:#}")),
                                 },
                                 "/review" | "/apply" => {
                                     let apply = command.trim() == "/apply";
                                     let (text, ready) = review_proposal(&ws, apply);
                                      chat.push_output(text);
                                     if apply && ready {
                                         pending = Some(Pending::Apply);
                                     }
                                 },
                                "/test" => {
                                    pending = Some(Pending::Test(false))
                                }
                                "/try" => pending = Some(Pending::Try),
                                "/clean-cache" => pending = Some(Pending::Clean),
                                "/export" => {
                                    operation = Some(Box::new(move || {
                                        let stamp = std::time::SystemTime::now()
                                            .duration_since(std::time::UNIX_EPOCH)?
                                            .as_nanos();
                                        let target = ws.root.with_file_name(format!(
                                            "{}-export-{stamp}",
                                            ws.root
                                                .file_name()
                                                .context("workspace name")?
                                                .to_string_lossy()
                                        ));
                                        ws.export(&target)?;
                                        Ok(Completed::Output(crate::ui_format!("Exported accepted files to {}. Live sources unchanged.", "已将验收通过的文件导出到 {}，真实源文件未改动。", "已將驗收通過的檔案匯出至 {}，實際來源檔案未改動。", crate::ui::display_path(&target))))
                                    }))
                                }
                                _ => unreachable!(),
                            },
                        }
                    }
                    _ => chat.push(
                        "assistant",
                        t("Unknown command. Type / to open the menu.").into(),
                    ),
                }
            } else if options.model.as_deref().is_none_or(|m| m.trim().is_empty()) {
                draft = Some(std::mem::take(&mut input));
                cursor = 0;
                chat.push("assistant", t("Choose a model with /model, or connect a provider with /provider. Your draft is kept and will return after model selection.").into());
            } else {
                let cancel = ai::Cancellation::default();
                active_request = Some(cancel.clone());
                operation = Some(send(
                    &ws,
                    &runtime,
                    &options,
                    &mut chat,
                    std::mem::take(&mut input),
                    cancel,
                ));
                cursor = 0;
            }
        }
        scroll_back = 0;
        if let Some(operation) = operation {
            busy = true;
            started = Instant::now();
            let tx = tx.clone();
            std::thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation))
                    .unwrap_or_else(|_| {
                        Err(anyhow::anyhow!(
                            "Background task failed; workspace retained."
                        ))
                    });
                let _ = tx.send(result);
            });
        }
    }
    if save_enabled {
        if let Some(ws) = &ws {
            chat.save(ws)?;
        }
    }
    Ok(())
}

fn review_proposal(ws: &Workspace, apply: bool) -> (String, bool) {
    let action = t(if apply { "apply" } else { "review" });
    if !ws.root.join("proposal.json").exists() {
        return (crate::ui_format!("No saved proposal to {action}. Ask for a configuration change first.\nUse /diff to view current workspace changes. No files were changed.", "没有可{action}的已保存提案。请先提出配置修改需求。\n用 /diff 查看当前工作区修改。未改动任何文件。", "沒有可{action}的已儲存提案。請先提出設定修改需求。\n用 /diff 查看目前工作區修改。未改動任何檔案。"), false);
    }
    let preview = (|| -> Result<(String, bool)> {
        let proposal = Proposal::load(ws)?;
        if proposal.revision != ws.revision()? {
            return Ok((t("The saved proposal is out of date: the working copy has changed since it was created (it may already have been applied).\nUse /diff to view current changes, or ask for a new proposal. No files were changed.").into(), false));
        }
        Ok((proposal.preview(ws)?, true))
    })();
    match preview {
        Ok(result) => result,
        Err(e) => (
            crate::ui_format!(
                "Could not {action} the saved proposal: {e:#}\nNo files were changed.",
                "无法{action}已保存的提案：{e:#}\n未改动任何文件。",
                "無法{action}已儲存的提案：{e:#}\n未改動任何檔案。"
            ),
            false,
        ),
    }
}

fn send(
    ws: &Option<Arc<Workspace>>,
    runtime: &std::path::Path,
    options: &AiOptions,
    chat: &mut Conversation,
    text: String,
    cancel: ai::Cancellation,
) -> Operation {
    let checkpoint = ws.as_deref().map(crate::checkpoints::capture).transpose();
    let (ws, runtime, options, history) = (
        ws.clone(),
        runtime.to_path_buf(),
        options.clone(),
        chat.messages.clone(),
    );
    chat.push("user", text.clone());
    match checkpoint {
        Ok(checkpoint) => {
            if let Some(message) = chat.messages.last_mut() { message.checkpoint = checkpoint; }
        }
        Err(e) => chat.push("assistant", format!("Could not save a rewind checkpoint for this input: {e:#}. This turn cannot be rewound.")),
    }
    Box::new(move || {
        Ok(Completed::Chat(ai::chat_with_cancel(
            ws.as_deref(),
            &runtime,
            &options,
            &history,
            &text,
            &cancel,
        )?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pasted_key(code: KeyCode) -> Event {
        Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn legacy_multiline_paste_keeps_all_newlines_out_of_submit_handling() {
        let mut events = vec![
            pasted_key(KeyCode::Char('中')),
            pasted_key(KeyCode::Char('文')),
            pasted_key(KeyCode::Enter),
            pasted_key(KeyCode::Char('b')),
            pasted_key(KeyCode::Enter),
        ]
        .into_iter();
        let mut queued = VecDeque::new();
        let text = legacy_paste(|| Ok(events.next()), &mut queued)
            .unwrap()
            .unwrap();
        assert_eq!(text, "\n中文\nb\n");
        let mut input = "first line".to_owned();
        let mut cursor = input.len();
        insert_input(&mut input, &mut cursor, &text);
        assert_eq!(input, "first line\n中文\nb\n");
        assert!(queued.is_empty());
        assert!(legacy_paste(|| Ok(None), &mut queued).unwrap().is_none());
    }

    #[test]
    fn legacy_paste_preserves_shortcuts_and_consumes_oversized_bursts() {
        let escape = pasted_key(KeyCode::Esc);
        let mut events = vec![escape.clone()].into_iter();
        let mut queued = VecDeque::new();
        assert!(legacy_paste(|| Ok(events.next()), &mut queued)
            .unwrap()
            .is_none());
        assert_eq!(queued.pop_front(), Some(escape));
        let mut events =
            vec![Event::Paste("x".repeat(16_385)), pasted_key(KeyCode::Enter)].into_iter();
        assert!(
            legacy_paste(|| Ok(events.next()), &mut queued)
                .unwrap()
                .unwrap()
                .len()
                > 16_384
        );
        assert!(events.next().is_none());
        assert!(queued.is_empty());
    }

    #[test]
    fn escape_cancels_only_llm_work_and_drops_late_reply_permissions() {
        let mut active = None;
        assert!(!cancel_llm_on_escape(KeyCode::Esc, &active));
        let token = ai::Cancellation::default();
        active = Some(token.clone());
        assert!(!cancel_llm_on_escape(KeyCode::Char('a'), &active));
        assert!(!token.is_cancelled());
        assert!(cancel_llm_on_escape(KeyCode::Esc, &active));
        assert!(token.is_cancelled());
        assert!(cancel_llm_on_escape(KeyCode::Esc, &active));
        let late_reply = Completed::Chat(ai::Reply {
            text: "late proposal".into(),
            proposal: true,
            usage: Default::default(),
        });
        assert!(matches!(
            finish_llm(Ok(late_reply), &mut active).unwrap(),
            Completed::Output(_)
        ));
        assert!(active.is_none());
        // The next job has its own token; no cancelled state or old permission
        // can bleed into either a fresh request or a non-LLM operation.
        active = Some(ai::Cancellation::default());
        assert!(matches!(
            finish_llm(
                Ok(Completed::Chat(ai::Reply {
                    text: "new reply".into(),
                    proposal: false,
                    usage: Default::default(),
                })),
                &mut active
            )
            .unwrap(),
            Completed::Chat(_)
        ));
        assert!(active.is_none());
        assert!(matches!(
            finish_llm(Ok(Completed::Cleared), &mut active).unwrap(),
            Completed::Cleared
        ));
    }

    #[test]
    fn command_menu_exposes_clear_but_not_baseline() {
        assert_eq!(command_matches("/clear").len(), 1);
        assert!(command_matches("/baseline").is_empty());
        assert!(!COMMANDS.iter().any(|command| command.contains("baseline")));
    }

    #[test]
    fn localized_commands_preserve_command_tokens_and_cjk_button_widths() {
        assert_eq!(command_matches("/language").len(), 1);
        for language in crate::i18n::Language::ALL {
            for command in COMMANDS {
                let translated = crate::i18n::translate(language, command);
                assert_eq!(
                    translated.split_whitespace().next(),
                    command.split_whitespace().next()
                );
                if language != crate::i18n::Language::English {
                    assert_ne!(translated, *command);
                }
            }
            for label in ["[ Confirm ]", "[ Cancel ]"] {
                let translated = crate::i18n::translate(language, label);
                let width = Line::raw(translated).width();
                assert_eq!(wrap_cells(translated, width as u16), vec![translated]);
                if language != crate::i18n::Language::English {
                    assert!(width < translated.len());
                }
            }
        }
    }

    #[test]
    fn proposal_review_distinguishes_missing_stale_invalid_and_ready() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        let shared = tmp.path().join("shared");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(&shared).unwrap();
        let ws = Workspace::init(&tmp.path().join("workspace"), &user, &shared).unwrap();
        let revision = ws.revision().unwrap();
        let path = ws.root.join("proposal.json");
        for apply in [false, true] {
            let (text, ready) = review_proposal(&ws, apply);
            assert!(text.starts_with("No saved proposal"));
            assert!(!ready);
        }
        let mut proposal = serde_json::json!({
            "revision": revision, "summary": "Review me", "edits": [],
            "suite": {"schema_id": "test", "cases": [{"name": "size", "send": "a",
                "options": {}, "assertions": [{"kind": "page_size", "value": 8}]}]}
        });
        std::fs::write(&path, proposal.to_string()).unwrap();
        for apply in [false, true] {
            let (text, ready) = review_proposal(&ws, apply);
            assert!(text.starts_with("Review me"));
            assert!(ready);
        }
        proposal["revision"] = "old".into();
        std::fs::write(&path, proposal.to_string()).unwrap();
        for apply in [false, true] {
            let (text, ready) = review_proposal(&ws, apply);
            assert!(text.starts_with("The saved proposal is out of date"));
            assert!(!text.contains("Proposal not applied"));
            assert!(!ready);
        }
        std::fs::write(&path, "invalid json").unwrap();
        for apply in [false, true] {
            let (text, ready) = review_proposal(&ws, apply);
            assert!(text.starts_with(if apply {
                "Could not apply"
            } else {
                "Could not review"
            }));
            assert!(!ready);
        }
        assert_eq!(ws.revision().unwrap(), revision);
        assert!(!ws.root.join("suite.json").exists());
    }

    #[test]
    fn cell_wrapping_preserves_cjk_combining_marks_and_emoji() {
        assert_eq!(wrap_cells("你好ab", 4), ["你好", "ab"]);
        assert_eq!(wrap_cells("e\u{301}好x", 3), ["e\u{301}好", "x"]);
        assert_eq!(wrap_cells("👩‍💻ab", 3), ["👩‍💻a", "b"]);
        assert_eq!(wrap_cells("a\nb\n", 5), ["a", "b", ""]);
        assert_eq!(wrap_cells("\t", 2), ["  ", "  "]);
    }

    #[test]
    fn directory_status_uses_two_rows_and_keeps_each_path_tail() {
        let paths = Some((
            Path::new("/long/目录/input/user"),
            Path::new("/long/共享/data/shared"),
        ));
        for width in [0, 1, 12, 40, 80, 140] {
            let rows = directory_status(paths, width);
            for row in &rows {
                assert!(!row.contains('\n'));
                assert!(Line::raw(row).width() <= usize::from(width));
            }
            if width >= 40 {
                assert_eq!(rows[0], "User: /long/目录/input/user");
                assert_eq!(rows[1], "Shared: /long/共享/data/shared");
            } else if width == 12 {
                assert!(rows[0].starts_with("User: …"));
                assert!(rows[0].ends_with("user"));
                assert!(rows[1].starts_with("Shared: …"));
                assert!(rows[1].ends_with("red"));
            }
        }
        assert_eq!(
            directory_status(None, 80),
            ["User: not set", "Shared: not set"]
        );
    }

    #[test]
    fn composer_edits_graphemes_at_cursor_instead_of_appending() {
        let mut input = "你e\u{301}👩‍💻好".to_owned();
        let mut cursor = input.len();
        move_cursor(&input, &mut cursor, KeyCode::Left, 20);
        assert_eq!(&input[cursor..], "好");
        move_cursor(&input, &mut cursor, KeyCode::Left, 20);
        assert_eq!(&input[cursor..], "👩‍💻好");
        delete_input(&mut input, &mut cursor, true);
        assert_eq!(input, "你👩‍💻好");
        delete_input(&mut input, &mut cursor, false);
        assert_eq!(input, "你好");
        insert_input(&mut input, &mut cursor, "中\n间");
        assert_eq!(input, "你中\n间好");
        assert_eq!(&input[cursor..], "好");
        move_cursor(&input, &mut cursor, KeyCode::Home, 20);
        assert_eq!(&input[cursor..], "间好");
        move_cursor(&input, &mut cursor, KeyCode::End, 20);
        assert_eq!(cursor, input.len());
        move_cursor(&input, &mut cursor, KeyCode::Right, 20);
        delete_input(&mut input, &mut cursor, false);
        assert_eq!(input, "你中\n间好");
        cursor = 0;
        delete_input(&mut input, &mut cursor, true);
        assert_eq!(cursor, 0);
        insert_input(&mut input, &mut cursor, "开头");
        assert!(input.starts_with("开头你"));
        let input = "first\r\nsecond";
        cursor = 0;
        move_cursor(input, &mut cursor, KeyCode::End, 20);
        assert_eq!(&input[cursor..], "\r\nsecond");
        move_cursor(input, &mut cursor, KeyCode::Right, 20);
        assert_eq!(&input[cursor..], "second");
    }

    #[test]
    fn composer_arrows_follow_wrapped_rows_and_scroll_to_cursor() {
        let input = "abcd你好ef";
        let mut cursor = input.len();
        assert_eq!(cursor_position(input, cursor, 4), (2, 2));
        move_cursor(input, &mut cursor, KeyCode::Up, 4);
        assert_eq!(&input[cursor..], "好ef");
        move_cursor(input, &mut cursor, KeyCode::Up, 4);
        assert_eq!(cursor, 2);
        move_cursor(input, &mut cursor, KeyCode::Down, 4);
        assert_eq!(&input[cursor..], "好ef");
        assert_eq!(cursor_position("abc好", 3, 4), (1, 0));
        use ratatui::{backend::TestBackend, Terminal};
        let mut terminal = Terminal::new(TestBackend::new(20, 3)).unwrap();
        let input = "first\nsecond\nthird\nfourth";
        terminal
            .draw(|frame| draw_composer(frame, frame.area(), input, 1, "P", None, true))
            .unwrap();
        assert_eq!(terminal.get_cursor_position().unwrap(), (2, 0).into());
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(1, 0)].symbol(), "f");
        assert_eq!(buffer[(1, 1)].symbol(), "s");
    }

    #[test]
    fn composer_reserves_a_cursor_cell_at_the_wrap_boundary() {
        assert_eq!(composer_lines("", 4), [""]);
        assert_eq!(composer_lines("你好", 4), ["你好", ""]);
        assert_eq!(composer_lines("abc好", 4), ["abc", "好"]);
        assert_eq!(composer_lines("abc\n", 4), ["abc", ""]);
    }

    #[test]
    fn composer_has_top_padding_two_input_rows_one_metadata_row_and_an_unpainted_status() {
        use ratatui::{backend::TestBackend, Terminal};
        assert_ne!(composer_style().bg, crate::render::message_style(false).bg);
        assert_ne!(composer_style().bg, crate::render::message_style(true).bg);
        assert_eq!(composer_style().bg, Some(Color::Rgb(30, 30, 30)));
        let mut terminal = Terminal::new(TestBackend::new(80, 6)).unwrap();
        for input in [
            "",
            "short",
            "first\nsecond",
            "hidden\nvisible\n你好e\u{301}👩‍💻",
        ] {
            terminal
                .draw(|frame| {
                    draw_composer(
                        frame,
                        Rect::new(0, 0, 80, 5),
                        input,
                        input.len(),
                        "Example",
                        Some("model-id"),
                        true,
                    );
                    frame.render_widget(
                        Paragraph::new(usage_status(None, &ai::Usage::default(), 80))
                            .style(status_style()),
                        Rect::new(0, 5, 80, 1),
                    );
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let row = |y| (0..80).map(|x| buffer[(x, y)].symbol()).collect::<String>();
            assert!(row(0).trim().is_empty());
            assert!(row(3).contains("Provider: Example · Model: model-id"));
            assert!(row(4).trim().is_empty());
            assert!(row(5).starts_with("Total tokens ↑— ↓—"));
            for y in 0..5 {
                for x in 0..80 {
                    assert_eq!(buffer[(x, y)].bg, composer_style().bg.unwrap());
                }
            }
            for x in 0..80 {
                assert_eq!(buffer[(x, 5)].bg, Color::Reset);
            }
            if input.starts_with("hidden") {
                assert!(row(1).contains("visible"));
                assert_eq!(buffer[(1, 2)].symbol(), "你");
                assert_eq!(buffer[(3, 2)].symbol(), "好");
                assert!(!row(1).contains("hidden"));
            }
        }
        for (width, height) in [(1, 1), (2, 2), (3, 3), (20, 3), (20, 4), (20, 5)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| {
                    draw_composer(
                        frame,
                        frame.area(),
                        "你好👩‍💻\ntext",
                        "你好👩‍💻\ntext".len(),
                        "P",
                        None,
                        true,
                    )
                })
                .unwrap();
        }
    }

    #[test]
    fn usage_status_shows_cumulative_and_last_turn_without_cost() {
        let usage = ai::Usage {
            requests: 1,
            input: Some(120),
            output: Some(30),
            total: Some(150),
            cached: Some(80),
            reasoning: None,
        };
        let total = ai::Usage {
            requests: 3,
            input: Some(1234),
            output: Some(56),
            total: Some(1290),
            cached: Some(100),
            reasoning: Some(20),
        };
        let sample = (usage, Duration::from_millis(1250));
        let text = usage_status(Some(&sample), &total, 140);
        assert!(text.contains("Total tokens ↑1234 ↓56 · total 1290 · cache 100 · reasoning 20"));
        assert!(text.contains("last ↑120 ↓30 · 3 calls · 1.2s"));
        assert!(!text.to_lowercase().contains("cost"));
        let compact = usage_status(Some(&sample), &total, 80);
        assert!(compact.contains("Total ↑1234 ↓56 · last ↑120 ↓30 · cache 100"));
        assert!(!compact.to_lowercase().contains("cost"));
        assert!(Line::raw(compact).width() <= 80);
        let empty = usage_status(None, &ai::Usage::default(), 80);
        assert!(empty.contains("Total tokens ↑— ↓— · cache —"));
        assert!(!empty.to_lowercase().contains("cost"));
    }

    #[test]
    fn metadata_truncation_preserves_unicode_and_sanitizes_names() {
        assert_eq!(truncate_cells("你好abc", 5), "你好…");
        assert_eq!(truncate_cells("e\u{301}👩‍💻tail", 4), "e\u{301}👩‍💻…");
        assert_eq!(truncate_cells("any", 0), "");
        assert_eq!(
            truncate_cells("line\nbreak\tescape\x1b", 80),
            "line break escape�"
        );
    }

    #[test]
    fn blank_composer_recalls_user_inputs_and_returns_to_empty() {
        let messages = vec![
            ai::Message {
                role: "user".into(),
                content: "第一条\n多行".into(),
                checkpoint: None,
                command_output: false,
            },
            ai::Message {
                role: "assistant".into(),
                content: "not an input".into(),
                checkpoint: None,
                command_output: false,
            },
            ai::Message {
                role: "user".into(),
                content: "第二条".into(),
                checkpoint: None,
                command_output: false,
            },
        ];
        let mut input = String::new();
        let mut position = None;
        recall_input(&mut input, &messages, &mut position, false);
        assert!(input.is_empty());
        recall_input(&mut input, &messages, &mut position, true);
        assert_eq!(input, "第二条");
        recall_input(&mut input, &messages, &mut position, true);
        assert_eq!(input, "第一条\n多行");
        recall_input(&mut input, &messages, &mut position, true);
        assert_eq!(input, "第一条\n多行");
        recall_input(&mut input, &messages, &mut position, false);
        assert_eq!(input, "第二条");
        recall_input(&mut input, &messages, &mut position, false);
        assert!(input.is_empty());
        assert!(position.is_none());
        input = "unfinished draft".into();
        recall_input(&mut input, &messages, &mut position, true);
        assert_eq!(input, "unfinished draft");
        input.clear();
        recall_input(&mut input, &[], &mut position, true);
        assert!(input.is_empty());
    }

    #[test]
    fn folding_is_per_message_and_uses_visual_rows() {
        assert!(wrap_cells(&"长".repeat(100), 10).len() > 12);
        let first = (0, "first".into());
        let second = (1, "second".into());
        let mut expanded = HashSet::new();
        toggle_message(&mut expanded, first.clone());
        assert!(expanded.contains(&first));
        assert!(!expanded.contains(&second));
        toggle_message(&mut expanded, second.clone());
        toggle_message(&mut expanded, first.clone());
        assert!(!expanded.contains(&first));
        assert!(expanded.contains(&second));
    }
}
