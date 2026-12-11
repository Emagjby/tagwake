//! Shared presentation for every screen: theme, styled rows, wrapping, and the frame
//! (header, body, and key-hint footer). Screens describe content; this module lays it out.

use std::io::{self, Write};

use crossterm::cursor::MoveTo;
use crossterm::execute;
use crossterm::style::{Attribute, Attributes, Color, ContentStyle, Print, StyledContent};
use crossterm::terminal::{Clear, ClearType};

/// Field values start in this column in the wide layout.
const VALUE_COLUMN: usize = 22;
/// Below this width, field labels stack above their values.
const WIDE_LAYOUT: usize = 64;
/// Layout math never assumes fewer columns than this.
const MIN_WIDTH: usize = 20;
const INDENT: usize = 2;
const HINT_GAP: usize = 3;

/// Interface glyphs that render one column wide in common terminals.
const NARROW_GLYPHS: &[char] = &[
    '─', '━', '●', '○', '▲', '✓', '✗', '▸', '›', '·', '▏', '←', '→', '↑', '↓',
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Theme {
    color: bool,
    attributes: bool,
}

impl Theme {
    /// Honors `NO_COLOR` (text attributes only) and `TERM=dumb` (no styling at all).
    pub(super) fn detect() -> Self {
        let dumb = std::env::var_os("TERM").is_some_and(|term| term == "dumb");
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        Self {
            color: !dumb && !no_color,
            attributes: !dumb,
        }
    }

    #[cfg(test)]
    pub(super) const PLAIN: Self = Self {
        color: false,
        attributes: false,
    };

    #[cfg(test)]
    pub(super) const FULL: Self = Self {
        color: true,
        attributes: true,
    };

    /// What `NO_COLOR` produces: bold, dim, and reverse, but no colors.
    #[cfg(test)]
    pub(super) const NO_COLOR: Self = Self {
        color: false,
        attributes: true,
    };

    fn style(self, span: &Span) -> ContentStyle {
        let mut style = ContentStyle::new();
        if !self.attributes {
            return style;
        }
        let (color, attribute) = match span.tone {
            Tone::Plain => (None, None),
            Tone::Muted => (None, Some(Attribute::Dim)),
            Tone::Strong => (None, Some(Attribute::Bold)),
            Tone::Accent => (Some(Color::DarkCyan), Some(Attribute::Bold)),
            Tone::Success => (Some(Color::DarkGreen), Some(Attribute::Bold)),
            Tone::Warning => (Some(Color::DarkYellow), Some(Attribute::Bold)),
            Tone::Danger => (Some(Color::DarkRed), Some(Attribute::Bold)),
        };
        let mut attributes = Attributes::default();
        if let Some(attribute) = attribute {
            attributes.set(attribute);
        }
        if span.chip {
            // Reverse video keeps chips legible on light and dark backgrounds alike.
            attributes.set(Attribute::Reverse);
            attributes.set(Attribute::Bold);
            attributes.unset(Attribute::Dim);
        }
        style.attributes = attributes;
        if self.color {
            style.foreground_color = color;
        }
        style
    }
}

/// The 16 standard ANSI hues follow the user's terminal theme, so they stay readable on
/// light and dark backgrounds. Every tone is paired with text or a symbol where it matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Plain,
    Muted,
    Strong,
    Accent,
    Success,
    Warning,
    Danger,
}

#[derive(Clone, Debug)]
pub(super) struct Span {
    text: String,
    tone: Tone,
    chip: bool,
}

pub(super) fn text(text: impl Into<String>, tone: Tone) -> Span {
    Span {
        text: text.into(),
        tone,
        chip: false,
    }
}

/// A padded, reverse-video label such as an environment badge or the primary action.
pub(super) fn chip(label: impl AsRef<str>, tone: Tone) -> Span {
    Span {
        text: format!(" {} ", label.as_ref()),
        tone,
        chip: true,
    }
}

pub(super) fn pad(columns: usize) -> Span {
    text(" ".repeat(columns), Tone::Plain)
}

#[derive(Clone, Debug, Default)]
pub(super) struct Row {
    spans: Vec<Span>,
    /// The terminal soft-wraps into this row: no line break is written before it, so
    /// selecting the text copies it without inserted newlines.
    soft: bool,
}

impl Row {
    fn new(spans: Vec<Span>) -> Self {
        Self { spans, soft: false }
    }

    fn width(&self) -> usize {
        self.spans.iter().map(|span| text_width(&span.text)).sum()
    }

    fn is_blank(&self) -> bool {
        self.spans.iter().all(|span| span.text.trim().is_empty())
    }

    #[cfg(test)]
    pub(super) fn is_soft(&self) -> bool {
        self.soft
    }

    #[cfg(test)]
    pub(super) fn width_in_cells(&self) -> usize {
        self.width()
    }

    #[cfg(test)]
    pub(super) fn plain(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

/// Columns a character occupies. Without a width table, unfamiliar non-ASCII characters
/// reserve two columns so content wraps early rather than overflowing.
pub(super) fn cells(character: char) -> usize {
    if character.is_ascii() || NARROW_GLYPHS.contains(&character) {
        1
    } else {
        2
    }
}

pub(super) fn text_width(text: &str) -> usize {
    text.chars().map(cells).sum()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Flow {
    /// Prose: wrap at spaces and align continuation lines with the first.
    Words,
    /// Exact values (SHAs, hosts, diagnostics): soft-wrap ASCII so a copy is byte-exact.
    Exact,
    /// Shell commands: always soft-wrap so copying preserves the command.
    Command,
}

pub(super) struct Body {
    width: usize,
    rows: Vec<Row>,
}

impl Body {
    pub(super) fn new(width: u16) -> Self {
        Self {
            width: usize::from(width).max(MIN_WIDTH),
            rows: Vec::new(),
        }
    }

    pub(super) fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub(super) fn into_rows(self) -> Vec<Row> {
        self.rows
    }

    /// Adds one blank row unless the body is empty or already ends with one.
    pub(super) fn gap(&mut self) {
        if self.rows.last().is_some_and(|row| !row.is_blank()) {
            self.rows.push(Row::default());
        }
    }

    pub(super) fn heading(&mut self, title: &str) {
        self.gap();
        self.rows.push(Row::new(vec![
            pad(INDENT),
            text(title.to_uppercase(), Tone::Accent),
        ]));
    }

    /// A labeled value. Wide layouts align values in one column; narrow layouts stack the
    /// label above its value. Values are wrapped, never clipped.
    pub(super) fn field(&mut self, label: &str, value: &str, tone: Tone) {
        self.field_with(label, value, tone, Flow::Exact);
    }

    pub(super) fn field_with(&mut self, label: &str, value: &str, tone: Tone, flow: Flow) {
        let label_width = text_width(label);
        let gap = VALUE_COLUMN.saturating_sub(INDENT + label_width).max(2);
        let inline_capacity = self.width.saturating_sub(INDENT + label_width + gap);
        let stacked_capacity = self.width.saturating_sub(INDENT * 2);
        let value_width = text_width(value);
        // Keep the value beside its label when it fits; otherwise stack it below, where it
        // has the full width. Only values too long for either position wrap.
        let inline = value_width <= inline_capacity
            || (value_width > stacked_capacity && self.width >= WIDE_LAYOUT);
        if inline {
            let prefix = vec![pad(INDENT), text(label, Tone::Plain), pad(gap)];
            self.flow(prefix, value, tone, flow);
        } else {
            self.rows
                .push(Row::new(vec![pad(INDENT), text(label, Tone::Plain)]));
            self.flow(vec![pad(INDENT * 2)], value, tone, flow);
        }
    }

    pub(super) fn paragraph(&mut self, indent: usize, value: &str, tone: Tone, flow: Flow) {
        self.flow(vec![pad(indent)], value, tone, flow);
    }

    /// A note led by a status symbol such as `!` or `✗`; wrapped lines align after it.
    pub(super) fn note(&mut self, symbol: &str, value: &str, tone: Tone) {
        let lead = vec![pad(INDENT), text(format!("{symbol} "), tone)];
        self.flow(lead, value, tone, Flow::Words);
    }

    /// Each line of `text` as its own exact paragraph, keeping blank lines.
    pub(super) fn lines(&mut self, text: &str, tone: Tone) {
        for line in text.lines() {
            if line.is_empty() {
                self.rows.push(Row::default());
            } else {
                self.paragraph(INDENT, line, tone, Flow::Exact);
            }
        }
    }

    /// A shell command, line by line. Each line soft-wraps, so a terminal copy of the
    /// block runs as printed.
    pub(super) fn command(&mut self, command: &str) {
        for line in command.lines() {
            self.paragraph(INDENT, line, Tone::Strong, Flow::Command);
        }
    }

    /// `lead` followed by `text` on one row when it fits; otherwise `text` wraps below,
    /// indented by `indent`.
    pub(super) fn lead(&mut self, lead: Vec<Span>, value: &str, tone: Tone, indent: usize) {
        let lead_width: usize = lead.iter().map(|span| text_width(&span.text)).sum();
        if lead_width + text_width(value) <= self.width {
            let mut spans = lead;
            spans.push(text(value, tone));
            self.rows.push(Row::new(spans));
        } else {
            self.rows.push(Row::new(lead));
            if !value.trim().is_empty() {
                self.paragraph(indent, value.trim_start(), tone, Flow::Words);
            }
        }
    }

    /// Items side by side, separated by `gap` columns; an item that would overflow starts
    /// a new row, so no item is ever split.
    pub(super) fn inline(&mut self, items: Vec<Vec<Span>>, gap: usize) {
        let mut current: Vec<Span> = Vec::new();
        let mut used = 0;
        for item in items {
            let item_width: usize = item.iter().map(width_of).sum();
            if !current.is_empty() && used + gap + item_width > self.width {
                self.rows.push(Row::new(std::mem::take(&mut current)));
            }
            if current.is_empty() {
                current.push(pad(INDENT));
                used = INDENT;
            } else {
                current.push(pad(gap));
                used += gap;
            }
            current.extend(item);
            used += item_width;
        }
        if !current.is_empty() {
            self.rows.push(Row::new(current));
        }
    }

    /// A row the caller has measured as short; it falls back to word wrapping if not.
    pub(super) fn row(&mut self, spans: Vec<Span>) {
        let row = Row::new(spans);
        if row.width() <= self.width {
            self.rows.push(row);
        } else {
            let text_only: String = row.spans.iter().map(|span| span.text.as_str()).collect();
            self.paragraph(INDENT, text_only.trim_start(), Tone::Plain, Flow::Words);
        }
    }

    fn flow(&mut self, prefix: Vec<Span>, value: &str, tone: Tone, flow: Flow) {
        debug_assert!(!value.contains('\n'), "rows hold a single line: {value:?}");
        let column: usize = prefix.iter().map(|span| text_width(&span.text)).sum();
        let capacity = self.width.saturating_sub(column).max(1);
        if text_width(value) <= capacity {
            let mut spans = prefix;
            spans.push(text(value, tone));
            self.rows.push(Row::new(spans));
            return;
        }
        let soft = match flow {
            Flow::Command => true,
            Flow::Exact => value.is_ascii(),
            Flow::Words => false,
        };
        if soft {
            // Fill each row exactly so the terminal's own wrap joins them on copy.
            let mut chunks = split_cells(value, capacity);
            let first = chunks.remove(0);
            let mut spans = prefix;
            spans.push(text(first, tone));
            self.rows.push(Row::new(spans));
            let rest: String = chunks.concat();
            for chunk in split_cells(&rest, self.width) {
                self.rows.push(Row {
                    spans: vec![text(chunk, tone)],
                    soft: true,
                });
            }
            return;
        }
        let pieces = match flow {
            Flow::Words => wrap_words(value, capacity),
            _ => split_cells(value, capacity),
        };
        let mut prefix = Some(prefix);
        for piece in pieces {
            let mut spans = prefix.take().unwrap_or_else(|| vec![pad(column)]);
            spans.push(text(piece, tone));
            self.rows.push(Row::new(spans));
        }
    }
}

/// Splits text into pieces of at most `limit` columns without splitting characters.
fn split_cells(text: &str, limit: usize) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut current = String::new();
    let mut columns = 0;
    for character in text.chars() {
        let cells = cells(character);
        if columns + cells > limit && !current.is_empty() {
            pieces.push(std::mem::take(&mut current));
            columns = 0;
        }
        current.push(character);
        columns += cells;
    }
    if !current.is_empty() || pieces.is_empty() {
        pieces.push(current);
    }
    pieces
}

fn wrap_words(text: &str, limit: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split(' ') {
        let needed = if current.is_empty() {
            text_width(word)
        } else {
            text_width(&current) + 1 + text_width(word)
        };
        if needed <= limit {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
            continue;
        }
        if !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        let mut pieces = split_cells(word, limit);
        current = pieces.pop().unwrap_or_default();
        lines.extend(pieces);
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Emphasis {
    Normal,
    Primary,
    Danger,
}

pub(super) struct Hint {
    keys: &'static str,
    label: String,
    emphasis: Emphasis,
}

pub(super) fn hint(keys: &'static str, label: impl Into<String>) -> Hint {
    Hint {
        keys,
        label: label.into(),
        emphasis: Emphasis::Normal,
    }
}

/// The screen's main action, drawn as a chip with a `▸` marker.
pub(super) fn primary(keys: &'static str, label: impl Into<String>) -> Hint {
    Hint {
        emphasis: Emphasis::Primary,
        ..hint(keys, label)
    }
}

/// A primary action with irreversible production consequences.
pub(super) fn danger(keys: &'static str, label: impl Into<String>) -> Hint {
    Hint {
        emphasis: Emphasis::Danger,
        ..hint(keys, label)
    }
}

impl Hint {
    /// The hint as the footer prints it, such as `Backspace Back`.
    #[cfg(test)]
    pub(super) fn plain(&self) -> String {
        format!("{} {}", self.keys, self.label)
    }

    fn spans(&self) -> Vec<Span> {
        match self.emphasis {
            Emphasis::Normal => vec![
                text(self.keys, Tone::Strong),
                text(format!(" {}", self.label), Tone::Plain),
            ],
            Emphasis::Primary => vec![chip(
                format!("▸ {} {}", self.keys, self.label),
                Tone::Strong,
            )],
            Emphasis::Danger => vec![chip(
                format!("▸ {} {}", self.keys, self.label),
                Tone::Danger,
            )],
        }
    }
}

/// Header, rules, and footer shared by every screen.
pub(super) struct Frame {
    pub(super) title: &'static str,
    pub(super) badge: Option<Span>,
    /// Heavy, colored rules for screens that commit to production.
    pub(super) alert: bool,
    pub(super) hints: Vec<Hint>,
    /// Right-aligned footer note, such as the scroll position.
    pub(super) status: Option<String>,
}

impl Frame {
    pub(super) fn new(title: &'static str, badge: Option<Span>, hints: Vec<Hint>) -> Self {
        Self {
            title,
            badge,
            alert: false,
            hints,
            status: None,
        }
    }

    fn header(&self, width: usize) -> Vec<Row> {
        let limit = width.saturating_sub(1);
        let title = text(self.title, Tone::Strong);
        let branded = vec![
            pad(INDENT),
            text("tagwake", Tone::Muted),
            text(" › ", Tone::Muted),
            title.clone(),
        ];
        let plain = vec![pad(INDENT), title];
        let badge_width = self.badge.as_ref().map_or(0, width_of);
        // Prefer one row: drop the product name before stacking the badge.
        for spans in [branded, plain] {
            let title_width = Row::new(spans.clone()).width();
            match &self.badge {
                Some(badge) if title_width + 2 + badge_width <= limit => {
                    let mut spans = spans;
                    spans.push(pad(limit - title_width - badge_width));
                    spans.push(badge.clone());
                    return vec![Row::new(spans)];
                }
                None if title_width <= limit => return vec![Row::new(spans)],
                _ => {}
            }
        }
        let mut rows: Vec<Row> = wrap_words(self.title, limit.saturating_sub(INDENT).max(1))
            .into_iter()
            .map(|line| Row::new(vec![pad(INDENT), text(line, Tone::Strong)]))
            .collect();
        if let Some(badge) = &self.badge {
            rows.push(Row::new(vec![pad(INDENT - 1), badge.clone()]));
        }
        rows
    }

    fn rule(&self, width: usize) -> Row {
        if self.alert {
            Row::new(vec![text("━".repeat(width), Tone::Danger)])
        } else {
            Row::new(vec![text("─".repeat(width), Tone::Muted)])
        }
    }

    fn footer(&self, width: usize) -> Vec<Row> {
        let limit = width.saturating_sub(1);
        let mut rows = Vec::new();
        let mut current: Vec<Span> = Vec::new();
        let mut used = 0;
        for spans in self.hints.iter().map(Hint::spans) {
            let hint_width: usize = spans.iter().map(width_of).sum();
            if !current.is_empty() && used + HINT_GAP + hint_width > limit {
                rows.push(Row::new(std::mem::take(&mut current)));
            }
            if current.is_empty() {
                // Chips carry their own leading space; either way the text starts in the
                // body's column.
                let lead = if spans[0].chip { INDENT - 1 } else { INDENT };
                current.push(pad(lead));
                used = lead;
            } else {
                current.push(pad(HINT_GAP));
                used += HINT_GAP;
            }
            current.extend(spans);
            used += hint_width;
        }
        if let Some(status) = &self.status {
            let status_width = text_width(status);
            if !current.is_empty() && used + HINT_GAP + status_width > limit {
                rows.push(Row::new(std::mem::take(&mut current)));
                used = 0;
            }
            current.push(pad(limit.saturating_sub(used + status_width)));
            current.push(text(status.clone(), Tone::Muted));
        }
        rows.push(Row::new(current));
        rows
    }

    /// Rows available to the body at this terminal size.
    pub(super) fn body_height(&self, (width, height): (u16, u16)) -> usize {
        let width = usize::from(width).max(MIN_WIDTH);
        let chrome = self.header(width).len() + self.footer(width).len() + 3;
        usize::from(height).saturating_sub(chrome)
    }

    /// Every screen row: header, rule, body, padding, rule, footer. When the body is
    /// taller than the space available, padding is dropped and the footer follows the
    /// body directly so the available actions stay visible.
    pub(super) fn layout(&self, size: (u16, u16), body: &[Row]) -> Vec<Row> {
        let width = usize::from(size.0).max(MIN_WIDTH);
        let height = usize::from(size.1);
        let mut rows = self.header(width);
        rows.push(self.rule(width));
        let footer = self.footer(width);
        let available = height.saturating_sub(rows.len() + 1 + footer.len());
        // On a short terminal, give up blank rows before anything else: first the spacer
        // under the header, then section gaps from the bottom up. Headings still separate
        // the sections, and no content is dropped.
        let mut excess = (body.len() + 1).saturating_sub(available);
        if excess == 0 {
            rows.push(Row::default());
        } else {
            excess -= 1;
        }
        let body_start = rows.len();
        let mut body: Vec<Row> = body.to_vec();
        for index in (0..body.len()).rev() {
            if excess == 0 {
                break;
            }
            if body[index].is_blank() && !body[index].soft {
                body.remove(index);
                excess -= 1;
            }
        }
        rows.extend(body);
        if let Some(first) = rows.get_mut(body_start) {
            first.soft = false;
        }
        let filler = height.saturating_sub(rows.len() + 1 + footer.len());
        rows.extend((0..filler).map(|_| Row::default()));
        rows.push(self.rule(width));
        rows.extend(footer);
        rows
    }

    /// The screen as terminal text. Soft rows are written without a line break so the
    /// terminal wraps into them.
    pub(super) fn compose(&self, theme: Theme, size: (u16, u16), body: &[Row]) -> String {
        let mut screen = String::new();
        for (index, row) in self.layout(size, body).iter().enumerate() {
            if index != 0 && !row.soft {
                screen.push_str("\r\n");
            }
            for span in &row.spans {
                push_span(&mut screen, theme, span);
            }
        }
        screen
    }
}

fn width_of(span: &Span) -> usize {
    text_width(&span.text)
}

fn push_span(screen: &mut String, theme: Theme, span: &Span) {
    let style = theme.style(span);
    if style == ContentStyle::new() {
        screen.push_str(&span.text);
    } else {
        screen.push_str(&StyledContent::new(style, span.text.as_str()).to_string());
    }
}

pub(super) fn present(output: &mut impl Write, screen: &str) -> io::Result<()> {
    execute!(output, MoveTo(0, 0), Clear(ClearType::All), Print(screen))
}
