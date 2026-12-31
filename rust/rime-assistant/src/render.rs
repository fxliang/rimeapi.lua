use crate::ui::printable;
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;

mod markdown;

pub fn message_style(user: bool) -> Style {
    if user {
        Style::default()
            .fg(Color::Rgb(245, 229, 208))
            .bg(Color::Rgb(46, 34, 25))
    } else {
        Style::default().fg(Color::Rgb(217, 233, 244))
    }
}

pub fn role_color(user: bool) -> Color {
    if user {
        Color::Rgb(245, 177, 79)
    } else {
        Color::Rgb(92, 194, 235)
    }
}

/// Decorate every visible USER message row, including code, empty lines and
/// folded summaries. Assistant replies and inter-message gaps have no rail.
pub fn role_bar(mut line: Line<'static>, width: u16, user: bool) -> Line<'static> {
    if !user {
        return line;
    }
    let bar = message_style(user).fg(role_color(user));
    if width <= 2 {
        return Line::from(Span::styled(
            match width {
                0 => "",
                1 => "▏",
                _ => "▏ ",
            },
            bar,
        ));
    }
    line.spans.insert(0, Span::styled("▏ ", bar));
    line
}

fn code_style() -> Style {
    Style::default()
        .fg(Color::Rgb(220, 225, 233))
        .bg(Color::Rgb(19, 23, 29))
}

pub fn padded(mut line: Line<'static>, width: u16, style: Style) -> Line<'static> {
    let padding = usize::from(width).saturating_sub(line.width());
    line.spans.push(Span::raw(" ".repeat(padding)));
    line.style = style;
    line
}

fn highlighted(text: &str, language: &str) -> Vec<Span<'static>> {
    let base = code_style();
    if language == "diff" {
        let color = if text.starts_with('+') {
            Color::Green
        } else if text.starts_with('-') {
            Color::Red
        } else if text.starts_with("@@") {
            Color::Cyan
        } else {
            Color::Rgb(220, 225, 233)
        };
        return vec![Span::styled(text.to_string(), base.fg(color))];
    }
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        let color = if chars[i] == '#'
            || (language == "lua" && chars[i..].starts_with(&['-', '-']))
            || (language == "json" && chars[i..].starts_with(&['/', '/']))
        {
            i = chars.len();
            Color::Rgb(150, 166, 155)
        } else if matches!(chars[i], '\'' | '"') {
            let quote = chars[i];
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i = (i + 2).min(chars.len());
                } else if chars[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            if chars[i..].iter().find(|c| !c.is_whitespace()) == Some(&':') {
                Color::Cyan
            } else {
                Color::Yellow
            }
        } else if chars[i].is_alphanumeric() || chars[i] == '_' {
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || "_./-".contains(chars[i])) {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            if chars[i..].iter().find(|c| !c.is_whitespace()) == Some(&':') {
                Color::Cyan
            } else if matches!(token.as_str(), "true" | "false" | "nil" | "null")
                || token.parse::<f64>().is_ok()
            {
                Color::Magenta
            } else if matches!(
                token.as_str(),
                "local"
                    | "function"
                    | "end"
                    | "return"
                    | "if"
                    | "then"
                    | "else"
                    | "elseif"
                    | "for"
                    | "while"
                    | "do"
                    | "in"
                    | "and"
                    | "or"
                    | "not"
            ) {
                Color::Blue
            } else {
                Color::Rgb(220, 225, 233)
            }
        } else {
            i += 1;
            Color::Rgb(220, 225, 233)
        };
        spans.push(Span::styled(
            chars[start..i].iter().collect::<String>(),
            base.fg(color),
        ));
    }
    spans
}

fn wrapped(spans: Vec<Span<'static>>, width: u16, style: Style) -> Vec<Line<'static>> {
    let indent = width.saturating_sub(1).min(2);
    wrap_content(spans, usize::from(width - indent))
        .into_iter()
        .map(|mut line| {
            line.spans
                .insert(0, Span::raw(" ".repeat(usize::from(indent))));
            padded(line, width, style)
        })
        .collect()
}

fn wrap_content(spans: Vec<Span<'static>>, inner: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut line = Line::default();
    let mut column = 0;
    for span in spans {
        for glyph in span.content.graphemes(true) {
            let cells = Line::raw(glyph).width();
            if column > 0 && column + cells > inner {
                lines.push(std::mem::take(&mut line));
                column = 0;
            }
            if cells <= inner {
                if let Some(last) = line.spans.last_mut().filter(|s| s.style == span.style) {
                    last.content.to_mut().push_str(glyph);
                } else {
                    line.spans.push(Span::styled(glyph.to_string(), span.style));
                }
                column += cells;
            }
        }
    }
    lines.push(line);
    lines
}

pub fn output_style() -> Style {
    message_style(false).bg(Color::Rgb(38, 38, 38))
}

pub fn output_lines(body: &str, width: u16) -> Vec<Line<'static>> {
    let style = output_style();
    let mut lines = plain_lines(&printable(body).replace('\t', "    "), width, style);
    // Keep syntax colors, including diff additions/deletions, on one background.
    for line in &mut lines {
        line.style = style;
        for span in &mut line.spans {
            span.style.bg = None;
        }
    }
    lines
}

pub fn message_lines(body: &str, width: u16, user: bool) -> Vec<Line<'static>> {
    let body = printable(body).replace('\t', "    ");
    if !user {
        return markdown::render(&body, width);
    }
    plain_lines(&body, width, message_style(user))
}

fn plain_lines(body: &str, width: u16, style: Style) -> Vec<Line<'static>> {
    let mut language: Option<String> = None;
    let mut fence = "";
    let mut diff = false;
    let mut rows = Vec::new();
    for text in body.split('\n') {
        let trimmed = text.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = &trimmed[..3];
            if language.is_none() {
                language = Some(trimmed[3..].trim().to_ascii_lowercase());
                fence = if marker == "```" { "```" } else { "~~~" };
                rows.extend(wrapped(
                    vec![Span::styled(
                        format!("┌ {}", language.as_deref().unwrap_or("code")),
                        code_style().fg(Color::Cyan),
                    )],
                    width,
                    code_style(),
                ));
                continue;
            } else if marker == fence {
                language = None;
                rows.extend(wrapped(
                    vec![Span::styled("└", code_style())],
                    width,
                    code_style(),
                ));
                continue;
            }
        }
        if language.is_none() {
            if text.starts_with("--- ") || text.starts_with("+++ ") || text.starts_with("@@ ") {
                diff = true;
            } else if !text.is_empty() && !text.starts_with(['+', '-', ' ', '@']) {
                diff = false;
            }
        }
        if let Some(language) = &language {
            rows.extend(wrapped(highlighted(text, language), width, code_style()));
        } else if diff {
            rows.extend(wrapped(highlighted(text, "diff"), width, code_style()));
        } else {
            rows.extend(wrapped(vec![Span::raw(text.to_string())], width, style));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_has_a_uniform_background_with_diff_colors() {
        let rows = output_lines("**log**\n\n@@ -1 +1 @@\n-old\n+新内容换行", 10);
        assert!(rows[0].to_string().contains("**log**"));
        assert!(rows.len() > 5);
        for row in &rows {
            assert_eq!(row.width(), 10);
            assert_eq!(row.style.bg, Some(Color::Rgb(38, 38, 38)));
            assert!(row.spans.iter().all(|s| s.style.bg.is_none()));
        }
        assert!(rows
            .last()
            .unwrap()
            .spans
            .iter()
            .any(|s| s.style.fg == Some(Color::Green)));
    }

    #[test]
    fn roles_use_warm_and_cool_palettes_with_readable_code() {
        assert_eq!(message_style(false).bg, None);
        assert!(message_style(true).bg.is_some());
        assert_eq!(role_color(true), Color::Rgb(245, 177, 79));
        assert_eq!(role_color(false), Color::Rgb(92, 194, 235));
        assert_ne!(code_style().bg, message_style(false).bg);
        let rows = message_lines(
            "Text\n```yaml\nmenu/page_size: 8 # comment\n```\nDone",
            60,
            false,
        );
        assert_eq!(rows[0].style, message_style(false));
        assert_eq!(rows[2].style, code_style());
        assert!(rows[2]
            .spans
            .iter()
            .any(|s| s.style.fg == Some(Color::Cyan)));
        assert!(rows[2]
            .spans
            .iter()
            .any(|s| s.style.fg == Some(Color::Magenta)));
        assert_eq!(rows.last().unwrap().style, message_style(false));
    }

    #[test]
    fn only_user_rail_covers_every_row_without_overwriting_code_styles() {
        use ratatui::{backend::TestBackend, widgets::Paragraph, Terminal};
        for user in [false, true] {
            let inner_width = if user { 28 } else { 30 };
            let rows = message_lines("Text\n\n```yaml\nsize: 8\n```\n你好👩‍💻", inner_width, user)
                .into_iter()
                .map(|row| role_bar(row, 30, user))
                .collect::<Vec<_>>();
            assert!(rows.iter().all(|row| row.width() == 30));
            for row in &rows {
                if user {
                    assert_eq!(row.spans[0].content, "▏ ");
                    assert_eq!(row.spans[0].style.fg, Some(role_color(user)));
                    assert_eq!(row.spans[0].style.bg, message_style(user).bg);
                } else {
                    assert!(!row.spans.iter().any(|span| span.content.contains('▏')));
                }
            }
            assert_eq!(rows[3].style, code_style());
            assert!(rows[3]
                .spans
                .iter()
                .any(|span| span.style.fg == Some(Color::Magenta)));
            let mut terminal = Terminal::new(TestBackend::new(30, rows.len() as u16)).unwrap();
            terminal
                .draw(|frame| frame.render_widget(Paragraph::new(rows.clone()), frame.area()))
                .unwrap();
            for y in 0..rows.len() as u16 {
                let cell = &terminal.backend().buffer()[(0, y)];
                if user {
                    assert_eq!(cell.symbol(), "▏");
                    assert_eq!(cell.fg, role_color(user));
                    assert_eq!(cell.bg, message_style(user).bg.unwrap());
                } else {
                    assert_eq!(cell.symbol(), " ");
                }
            }
        }
        for width in 0u16..8 {
            let rows = message_lines(
                "你好\n\n```json\n{\"a\": 8}\n```",
                width.saturating_sub(2),
                true,
            );
            for row in rows {
                assert!(role_bar(row, width, true).width() <= usize::from(width));
            }
        }
    }

    #[test]
    fn code_wraps_unicode_without_exposing_terminal_control_sequences() {
        let rows = message_lines(
            "```json\n{\"名称\": true, \"emoji\": \"👩‍💻\"}\n```\n\x1b[31m",
            14,
            false,
        );
        assert!(rows.iter().all(|line| line.width() <= 14));
        assert!(!rows
            .iter()
            .flat_map(|line| &line.spans)
            .any(|s| s.content.contains('\x1b')));
        let rows = message_lines("--- a/file\n+++ b/file\n@@ -1 +1 @@\n-old\n+new", 40, false);
        assert!(rows[3].spans.iter().any(|s| s.style.fg == Some(Color::Red)));
        assert!(rows[4]
            .spans
            .iter()
            .any(|s| s.style.fg == Some(Color::Green)));
        let lua = message_lines(
            "```lua\nlocal size = 8 -- comment\nreturn \"hello\"\n```",
            60,
            false,
        );
        for color in [Color::Blue, Color::Magenta, Color::Yellow] {
            assert!(lua
                .iter()
                .flat_map(|line| &line.spans)
                .any(|s| s.style.fg == Some(color)));
        }
        for width in 1..5 {
            assert!(message_lines("```json\n{\"键\": 8}\n```", width, false)
                .iter()
                .all(|line| line.width() <= usize::from(width)));
        }
    }
}
