use super::{code_style, highlighted, message_style, padded, role_color, wrap_content};
use crate::ui::printable;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use std::mem::take;

type Spans = Vec<Span<'static>>;

// Protect bare unified diffs from list and emphasis parsing. Leave fenced
// examples alone, including examples containing a diff inside another language.
fn fence_diffs(body: &str, starts: &mut Vec<usize>) -> String {
    let mut blocks = Parser::new(body)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            matches!(event, Event::Start(Tag::CodeBlock(_))).then_some(range)
        })
        .peekable();
    let mut out = String::new();
    let mut diff = false;
    let mut offset = 0;
    for line in body.lines() {
        while blocks.peek().is_some_and(|r| r.end <= offset) {
            blocks.next();
        }
        let in_code = blocks.peek().is_some_and(|r| r.contains(&offset));
        let header = line.starts_with("@@ ")
            || line.starts_with("+++ ")
            || (line.starts_with("--- ") && !line[4..].trim().is_empty());
        if diff && !line.starts_with(['+', '-', ' ', '@', '\\']) {
            out.push_str("```\n");
            diff = false;
        }
        if header && !diff && !in_code {
            starts.push(out.len());
            out.push_str("```diff\n");
            diff = true;
        }
        out.push_str(line);
        out.push('\n');
        offset += line.len() + 1;
    }
    out
}

struct Layout {
    width: u16,
    rows: Vec<Line<'static>>,
    // Each nested block has a first-line marker and a continuation prefix.
    prefixes: Vec<(String, String)>,
    pending: Spans,
}

impl Layout {
    fn prefix(&self, continuation: bool) -> String {
        let mut prefix = String::new();
        let limit = usize::from(self.width.saturating_sub(2));
        let mut used = 0;
        for part in std::iter::once("  ").chain(self.prefixes.iter().map(|p| {
            if continuation {
                p.1.as_str()
            } else {
                p.0.as_str()
            }
        })) {
            used += part.chars().count();
            if used > limit {
                break;
            }
            prefix.push_str(part);
        }
        prefix
    }

    fn available(&self) -> usize {
        usize::from(self.width) - self.prefix(false).chars().count()
    }

    fn emit(&mut self, spans: Spans, style: Style) {
        let prefix = self.prefix(false);
        let continuation = self.prefix(true);
        for (marker, next) in &mut self.prefixes {
            if marker != next {
                marker.clone_from(next);
            }
        }
        let available = usize::from(self.width) - prefix.chars().count();
        for (i, mut row) in wrap_content(spans, available).into_iter().enumerate() {
            let margin = if i == 0 { &prefix } else { &continuation };
            row.spans.insert(
                0,
                Span::styled(margin.clone(), Style::default().fg(role_color(false))),
            );
            self.rows.push(padded(row, self.width, style));
        }
    }

    fn flush(&mut self) {
        if !self.pending.is_empty() {
            let spans = take(&mut self.pending);
            self.emit(spans, message_style(false));
        }
    }

    fn table(&mut self, rows: Vec<Vec<Spans>>, align: &[Alignment]) {
        let n = align.len();
        let base = message_style(false);
        let border = Style::default().fg(role_color(false));
        if n == 0 || self.available() < 3 * n + 1 {
            for (i, row) in rows.into_iter().enumerate() {
                if i > 0 {
                    self.emit(
                        vec![Span::styled("─".repeat(self.available()), border)],
                        base,
                    );
                }
                for cell in row {
                    self.emit(cell, base);
                }
            }
            return;
        }
        let mut widths = vec![2; n];
        for row in &rows {
            for (w, cell) in widths.iter_mut().zip(row) {
                *w = (*w).max(cell.iter().map(Span::width).sum());
            }
        }
        // Share remaining space among columns that still have wrapped text.
        let mut remaining = self.available() - n - 1;
        let mut order: Vec<_> = (0..n).collect();
        order.sort_by_key(|&i| widths[i]);
        for (k, i) in order.into_iter().enumerate() {
            widths[i] = widths[i].min(remaining / (n - k));
            remaining -= widths[i];
        }
        let rule = |left, mid: &str, right| {
            let bars = widths
                .iter()
                .map(|&w| "─".repeat(w))
                .collect::<Vec<_>>()
                .join(mid);
            vec![Span::styled(format!("{left}{bars}{right}"), border)]
        };
        self.emit(rule('┌', "┬", '┐'), base);
        for (i, mut row) in rows.into_iter().enumerate() {
            if i == 1 {
                self.emit(rule('├', "┼", '┤'), base);
            }
            row.resize_with(n, Vec::new);
            let mut cells: Vec<_> = row
                .into_iter()
                .zip(&widths)
                .map(|(cell, &w)| wrap_content(cell, w))
                .collect();
            let height = cells.iter().map(Vec::len).max().unwrap_or(0);
            for y in 0..height {
                let mut line = vec![Span::styled("│", border)];
                for (j, cell) in cells.iter_mut().enumerate() {
                    let text = cell.get_mut(y).map(take).unwrap_or_default();
                    let space = widths[j].saturating_sub(text.width());
                    let left = match align[j] {
                        Alignment::Right => space,
                        Alignment::Center => space / 2,
                        _ => 0,
                    };
                    line.push(Span::raw(" ".repeat(left)));
                    line.extend(text.spans);
                    line.push(Span::raw(" ".repeat(space - left)));
                    line.push(Span::styled("│", border));
                }
                self.emit(line, base);
            }
        }
        self.emit(rule('└', "┴", '┘'), base);
    }
}

pub(super) fn render(body: &str, width: u16) -> Vec<Line<'static>> {
    let fenced;
    let mut bare_diffs = Vec::new();
    let body = if body.contains("--- ") || body.contains("+++ ") || body.contains("@@ ") {
        fenced = fence_diffs(body, &mut bare_diffs);
        &fenced
    } else {
        body
    };
    let mut layout = Layout {
        width,
        rows: vec![],
        prefixes: vec![],
        pending: vec![],
    };
    let mut styles = Vec::new();
    let mut style = Style::default();
    let mut lists = Vec::new();
    let mut language = None;
    let mut bare = false;
    let mut code = String::new();
    let mut table = Vec::new();
    let mut align = Vec::new();
    let mut depth = 0usize;
    let mut end = 0;
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        if depth == 0 && end > 0 && range.start > end && body[end..range.start].contains('\n') {
            layout.emit(vec![], message_style(false));
        }
        match event {
            Event::Start(tag) => {
                depth += 1;
                styles.push(style);
                match tag {
                    Tag::Heading { level, .. } => {
                        let color = match level {
                            HeadingLevel::H1 => role_color(false),
                            HeadingLevel::H2 => Color::LightCyan,
                            _ => Color::LightYellow,
                        };
                        style = style.fg(color).add_modifier(Modifier::BOLD);
                    }
                    Tag::Strong => style = style.add_modifier(Modifier::BOLD),
                    Tag::TableHead => {
                        table.push(Vec::new());
                        style = style.add_modifier(Modifier::BOLD);
                    }
                    Tag::Emphasis => style = style.add_modifier(Modifier::ITALIC),
                    Tag::Strikethrough => style = style.add_modifier(Modifier::CROSSED_OUT),
                    Tag::Link { .. } | Tag::Image { .. } => {
                        style = style
                            .fg(Color::LightBlue)
                            .add_modifier(Modifier::UNDERLINED)
                    }
                    Tag::BlockQuote(_) => {
                        layout.flush();
                        layout.prefixes.push(("│ ".into(), "│ ".into()));
                        style = style.fg(Color::Rgb(161, 183, 201));
                    }
                    Tag::List(start) => {
                        layout.flush();
                        lists.push(start);
                    }
                    Tag::Item => {
                        let marker = match lists.last_mut() {
                            Some(Some(n)) => {
                                let s = format!("{n}. ");
                                *n += 1;
                                s
                            }
                            _ => "• ".into(),
                        };
                        let spaces = " ".repeat(marker.chars().count());
                        layout.prefixes.push((marker, spaces));
                    }
                    Tag::CodeBlock(kind) => {
                        layout.flush();
                        let lang = match kind {
                            CodeBlockKind::Indented => "code".into(),
                            CodeBlockKind::Fenced(info) => {
                                printable(info.split_whitespace().next().unwrap_or("code"))
                                    .to_ascii_lowercase()
                            }
                        };
                        bare = bare_diffs.binary_search(&range.start).is_ok();
                        if !bare {
                            layout.emit(
                                vec![Span::styled(
                                    format!("┌ {lang}"),
                                    code_style().fg(Color::Cyan),
                                )],
                                code_style(),
                            );
                        }
                        language = Some(lang);
                    }
                    Tag::Table(cols) => {
                        layout.flush();
                        align = cols;
                    }
                    Tag::TableRow => table.push(Vec::new()),
                    _ => {}
                }
            }
            Event::End(tag) => {
                depth -= 1;
                style = styles.pop().unwrap_or_default();
                match tag {
                    TagEnd::Item | TagEnd::BlockQuote(_) => {
                        layout.flush();
                        layout.prefixes.pop();
                    }
                    TagEnd::List(_) => {
                        lists.pop();
                    }
                    TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::HtmlBlock => layout.flush(),
                    TagEnd::CodeBlock => {
                        let lang = language.take().unwrap_or_default();
                        for line in code.lines() {
                            layout.emit(highlighted(line, &lang), code_style());
                        }
                        code.clear();
                        if !bare {
                            layout.emit(vec![Span::styled("└", code_style())], code_style());
                        }
                    }
                    TagEnd::TableCell => {
                        if let Some(row) = table.last_mut() {
                            row.push(take(&mut layout.pending));
                        }
                    }
                    TagEnd::Table => layout.table(take(&mut table), &align),
                    _ => {}
                }
            }
            Event::Text(text) if language.is_some() => code.push_str(&text),
            Event::Text(text) | Event::InlineHtml(text) | Event::Html(text) => {
                // Entities can decode to controls even after source sanitization.
                for chunk in printable(&text).split_inclusive('\n') {
                    layout.pending.push(Span::styled(
                        chunk.trim_end_matches('\n').replace('\t', "    "),
                        style,
                    ));
                    if chunk.ends_with('\n') {
                        layout.flush();
                    }
                }
            }
            Event::Code(text) => layout.pending.push(Span::styled(
                text.into_string(),
                style.patch(code_style()).fg(Color::LightGreen),
            )),
            Event::SoftBreak | Event::HardBreak => layout.flush(),
            Event::TaskListMarker(done) => layout
                .pending
                .push(Span::styled(if done { "☑ " } else { "☐ " }, style)),
            Event::Rule => {
                layout.flush();
                layout.emit(
                    vec![Span::styled(
                        "─".repeat(layout.available()),
                        style.fg(role_color(false)),
                    )],
                    message_style(false),
                );
            }
            _ => {}
        }
        if depth == 0 {
            end = range.end;
        }
    }
    layout.flush();
    if layout.rows.is_empty() {
        layout.emit(vec![], message_style(false));
    }
    layout.rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assistant_styles_and_literal_user_input() {
        let body = "# 标题\n\n**粗体** *斜体* ~~删除~~ `x_y` [链接](https://example.com)\n\n---";
        let rows = render(body, 60);
        let contains = |text: &str, modifier| {
            rows.iter()
                .flat_map(|row| &row.spans)
                .any(|s| s.content.contains(text) && s.style.add_modifier.contains(modifier))
        };
        for (text, modifier) in [
            ("标题", Modifier::BOLD),
            ("粗体", Modifier::BOLD),
            ("斜体", Modifier::ITALIC),
            ("删除", Modifier::CROSSED_OUT),
            ("链接", Modifier::UNDERLINED),
        ] {
            assert!(contains(text, modifier), "{text}");
        }
        assert!(rows
            .iter()
            .flat_map(|row| &row.spans)
            .any(|s| s.content == "x_y" && s.style.bg == code_style().bg));
        assert!(rows.last().unwrap().to_string().contains("────"));
        assert!(super::super::message_lines(body, 60, true)[2]
            .to_string()
            .contains("**粗体**"));
    }

    #[test]
    fn nested_lists_keep_quote_and_hanging_indent() {
        let rows = render("> 3. 项目\n>    - 中文中文中文\n> 4. 完成", 13);
        let text: Vec<_> = rows
            .iter()
            .map(|r| r.to_string().trim_end().to_owned())
            .collect();
        assert_eq!(
            text,
            [
                "  │ 3. 项目",
                "  │    • 中文",
                "  │      中文",
                "  │      中文",
                "  │ 4. 完成"
            ]
        );
    }

    #[test]
    fn table_wraps_without_losing_cjk_or_emoji() {
        let table = "|名称|值|\n|:---|---:|\n|**中文测试**|👩‍💻|";
        for width in 2..32 {
            let rows = render(table, width);
            assert!(rows.iter().all(|row| row.width() == usize::from(width)));
            let text: String = rows.iter().map(Line::to_string).collect();
            for s in ["中", "文", "测", "试", "👩‍💻"] {
                assert!(text.contains(s), "{width}: {text}");
            }
            if width >= 9 {
                assert!(text.contains('┬') && text.contains('┴'));
            }
        }
    }

    #[test]
    fn code_stays_literal_and_entities_cannot_inject_escapes() {
        let rows = render(
            "&#27;[31m\n\n```yaml\n--- a/file\n**literal**\n```\n\n**结束**",
            40,
        );
        let text: String = rows.iter().map(Line::to_string).collect();
        assert!(!text.contains('\x1b'));
        assert!(text.contains("**literal**"));
        assert!(!text.contains("**结束**"));
        assert_eq!(text.matches('┌').count(), 1);
    }
}
