use std::collections::VecDeque;
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use regex::Regex;
use std::sync::LazyLock;
use vt100::{Callbacks, Color, Parser, Screen};

use crate::theme::{RgbColor, TerminalPalette};

const SCROLLBACK_CAPACITY: usize = 10_000;
const MAX_BLOCKS: usize = 100;

static PROMPT_USER_HOST_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|\s)(?:\[[^\]]+\]|[\w.-]+@[\w.-]+)[^\n]*[#$%>]\s*$").unwrap()
});
static PROMPT_SIMPLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\w.-]+:[^\s]*[#$%>]\s*$").unwrap());
static PROMPT_ARROW_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*[➜➔➤❯›»λ]\s+\S").unwrap());
static PROMPT_END_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)[$#%>❯›»λ]\s*$").unwrap());

static NON_SHELL_REPL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:mysql|mariadb|sqlite|postgres|psql|redis|irb|pry|lua|php|node|mongo|mongosh|ftp|sftp|gdb|lldb)\b[^>]*>\s*$").unwrap()
});
static PYTHON_REPL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:>>>|\.\.\.)\s*$").unwrap());
static YES_NO_PROMPT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[yYnN]\/[yYnN]\]\s*$").unwrap());
static PASSWORD_PROMPT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:password|passphrase|密码|口令)[^:\r\n]*[:：]\s*$").unwrap());

pub fn looks_like_prompt_text(text: &str) -> bool {
    PROMPT_USER_HOST_RE.is_match(text)
        || PROMPT_SIMPLE_RE.is_match(text)
        || PROMPT_ARROW_RE.is_match(text)
        || PROMPT_END_RE.is_match(text)
}

pub fn is_interactive_non_shell_prompt(text: &str) -> bool {
    PYTHON_REPL_RE.is_match(text)
        || NON_SHELL_REPL_RE.is_match(text)
        || YES_NO_PROMPT_RE.is_match(text)
        || PASSWORD_PROMPT_RE.is_match(text)
}

#[derive(Debug, Default)]
struct ScrollTracker {
    discarded_rows: Arc<Mutex<usize>>,
}

impl Callbacks for ScrollTracker {
    fn on_scroll(&mut self, _contents: vt100::capture::RowContents<'_>, alternate_screen: bool) {
        if !alternate_screen {
            if let Ok(mut guard) = self.discarded_rows.lock() {
                *guard += 1;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CellPos {
    pub abs_row: usize,
    pub col: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalBlock {
    pub id: u64,
    pub start_row: usize,
    pub end_row: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleBlockRect {
    pub id: u64,
    pub top_row: u16,
    pub height_rows: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedSpan {
    pub x_col: u16,
    pub width_cols: u16,
    pub text: String,
    pub fg: RgbColor,
    pub bg: RgbColor,
    pub has_bg: bool,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub is_wide: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedRow {
    pub row_idx: u16,
    pub spans: Vec<RenderedSpan>,
}

pub struct TerminalEmulator {
    parser: Parser<ScrollTracker>,
    discarded_rows: Arc<Mutex<usize>>,
    pub rows: u16,
    pub cols: u16,
    pub line_buffer: String,
    pub suspend_tracking: bool,
    pub dismissed_prefix: String,
    pending_command_start: Option<usize>,
    blocks: VecDeque<TerminalBlock>,
    next_block_id: u64,
    last_output_at: Option<Instant>,
    pub selection_anchor: Option<CellPos>,
    pub selection_focus: Option<CellPos>,
    pub disconnected: bool,
}

impl TerminalEmulator {
    pub fn new(cols: u16, rows: u16) -> Self {
        let cols = cols.max(10);
        let rows = rows.max(4);
        let discarded_rows = Arc::new(Mutex::new(0usize));
        let tracker = ScrollTracker {
            discarded_rows: discarded_rows.clone(),
        };
        let parser = Parser::new_with_callbacks(
            NonZeroU16::new(rows).unwrap(),
            NonZeroU16::new(cols).unwrap(),
            SCROLLBACK_CAPACITY,
            tracker,
        );
        Self {
            parser,
            discarded_rows,
            rows,
            cols,
            line_buffer: String::new(),
            suspend_tracking: false,
            dismissed_prefix: String::new(),
            pending_command_start: None,
            blocks: VecDeque::new(),
            next_block_id: 1,
            last_output_at: None,
            selection_anchor: None,
            selection_focus: None,
            disconnected: false,
        }
    }

    pub fn discarded_rows(&self) -> usize {
        self.discarded_rows.lock().map(|g| *g).unwrap_or(0)
    }

    pub fn scrollback_len(&self) -> usize {
        self.parser.screen().scrollback_len()
    }

    pub fn scroll_offset(&self) -> usize {
        self.parser.screen().scrollback()
    }

    pub fn set_scrollback(&mut self, offset: usize) {
        self.parser.screen_mut().set_scrollback(offset);
    }

    pub fn scroll_by_delta(&mut self, lines: isize) {
        let current = self.parser.screen().scrollback() as isize;
        let max_scroll = self.parser.screen().scrollback_len() as isize;
        let next = (current + lines).clamp(0, max_scroll) as usize;
        self.parser.screen_mut().set_scrollback(next);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.parser.screen_mut().set_scrollback(0);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> bool {
        let cols = cols.max(10);
        let rows = rows.max(4);
        if cols == self.cols && rows == self.rows {
            return false;
        }
        self.cols = cols;
        self.rows = rows;
        self.parser
            .screen_mut()
            .set_size(NonZeroU16::new(rows).unwrap(), NonZeroU16::new(cols).unwrap());
        true
    }

    pub fn process_bytes(&mut self, data: &[u8]) {
        self.parser.process(data);
        self.last_output_at = Some(Instant::now());
        self.prune_expired_blocks();
    }

    pub fn write_local_banner(&mut self, msg: &str) {
        self.parser.process(msg.as_bytes());
    }

    pub fn clear_screen(&mut self) {
        self.parser.process(b"\x1b[2J\x1b[H\x1b[3J");
        self.blocks.clear();
        self.clear_selection();
        self.pending_command_start = None;
    }

    pub fn top_visible_abs_row(&self) -> usize {
        let screen = self.parser.screen();
        if screen.alternate_screen() {
            return 0;
        }
        let history_top = self.discarded_rows();
        let sb_len = screen.scrollback_len();
        let offset = screen.scrollback().min(sb_len);
        history_top + (sb_len - offset)
    }

    pub fn live_cursor_abs_pos(&self) -> CellPos {
        let screen = self.parser.screen();
        let (r, c) = screen.cursor_position();
        let abs_row = if screen.alternate_screen() {
            usize::from(r)
        } else {
            self.discarded_rows() + screen.scrollback_len() + usize::from(r)
        };
        CellPos { abs_row, col: c }
    }

    pub fn cursor_visible_pos(&self) -> Option<(u16, u16)> {
        let screen = self.parser.screen();
        if screen.hide_cursor() {
            return None;
        }
        if !screen.alternate_screen() && screen.scrollback() > 0 {
            return None;
        }
        let (r, c) = screen.cursor_position();
        Some((r, c))
    }

    pub fn alternate_screen(&self) -> bool {
        self.parser.screen().alternate_screen()
    }

    pub fn application_cursor(&self) -> bool {
        self.parser.screen().application_cursor()
    }

    pub fn bracketed_paste(&self) -> bool {
        self.parser.screen().bracketed_paste()
    }

    pub fn current_cursor_line_text(&self) -> String {
        let screen = self.parser.screen();
        let (row, _) = screen.cursor_position();
        self.visible_row_text_with_screen(screen, row)
    }

    pub fn current_line_before_cursor(&self) -> String {
        let screen = self.parser.screen();
        let (row, col) = screen.cursor_position();
        self.read_visible_row_sliced(row, 0, col)
    }

    pub fn is_password_prompt(&self) -> bool {
        let before = self.current_line_before_cursor();
        let trimmed = before.trim();
        if trimmed.is_empty() {
            return false;
        }
        // Strip any echoed user input at the end so filenames like `cat db-password.txt`
        // never trigger false password-prompt detection.
        let prompt_candidate = if !self.line_buffer.is_empty() {
            trimmed
                .strip_suffix(self.line_buffer.trim_end())
                .unwrap_or(trimmed)
                .trim_end()
        } else {
            trimmed
        };
        if looks_like_prompt_text(prompt_candidate) {
            return false;
        }
        PASSWORD_PROMPT_RE.is_match(prompt_candidate)
    }

    pub fn looks_like_prompt(&self) -> bool {
        let line = self.current_cursor_line_text();
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            return false;
        }
        looks_like_prompt_text(trimmed) && !is_interactive_non_shell_prompt(trimmed)
    }

    pub fn is_shell_prompt(&self) -> bool {
        !self.alternate_screen() && !self.is_password_prompt()
    }

    /// Processes user input sent to the PTY for line-buffer completion & block tracking.
    /// Returns completed command lines that should be saved to MRU history.
    pub fn track_user_input(&mut self, input: &str) -> (Vec<String>, bool) {
        let mut recorded_commands = Vec::new();
        let mut close_palette = false;

        // Unwrap bracketed paste markers so pasted commands still create blocks & history.
        let cleaned;
        let active_input = if input.contains("\x1b[200~") || input.contains("\x1b[201~") {
            cleaned = input.replace("\x1b[200~", "").replace("\x1b[201~", "");
            cleaned.as_str()
        } else {
            input
        };

        let mut chars = active_input.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' {
                // Skip full CSI (`\x1b[...<final>`) or SS3 (`\x1bO<final>`) escape sequence
                // so arrow keys (`\x1b[A`) never pollute `line_buffer` or `recent_commands`.
                match chars.peek().copied() {
                    Some('[') => {
                        chars.next();
                        while let Some(&c) = chars.peek() {
                            chars.next();
                            if ('@'..='~').contains(&c) {
                                break;
                            }
                        }
                    }
                    Some('O') => {
                        chars.next();
                        chars.next();
                    }
                    Some(_) => {
                        chars.next();
                    }
                    None => {}
                }
                self.line_buffer.clear();
                self.suspend_tracking = true;
                close_palette = true;
                continue;
            }

            if ch == '\r' || ch == '\n' {
                let cmd = self.line_buffer.trim().to_string();
                if !cmd.is_empty() {
                    recorded_commands.push(cmd);
                }
                if !self.alternate_screen() && !self.is_password_prompt() {
                    let cursor_abs = self.live_cursor_abs_pos().abs_row;
                    self.close_open_block(cursor_abs.saturating_sub(1));
                    let anchor = self.pending_command_start.take().unwrap_or(cursor_abs);
                    self.begin_block(anchor);
                } else {
                    self.pending_command_start = None;
                }
                self.line_buffer.clear();
                self.suspend_tracking = false;
                close_palette = true;
            } else if ch == '\x03' {
                if !self.alternate_screen() {
                    let cursor_abs = self.live_cursor_abs_pos().abs_row;
                    self.close_open_block(cursor_abs);
                }
                self.pending_command_start = None;
                self.line_buffer.clear();
                self.suspend_tracking = false;
                close_palette = true;
            } else if ch == '\x15' {
                self.pending_command_start = None;
                self.line_buffer.clear();
                self.suspend_tracking = false;
                close_palette = true;
            } else if ch == '\x7f' || ch == '\x08' {
                self.line_buffer.pop();
                if self.line_buffer.is_empty() {
                    self.pending_command_start = None;
                }
            } else if ch == '\t' {
                self.line_buffer.clear();
                self.suspend_tracking = true;
                close_palette = true;
            } else if ch == '\x17' {
                let trimmed = self.line_buffer.trim_end_matches(char::is_whitespace);
                let without_word = trimmed.trim_end_matches(|c: char| !c.is_whitespace());
                self.line_buffer.truncate(without_word.len());
            } else if ch < ' ' {
                self.line_buffer.clear();
                self.suspend_tracking = true;
                close_palette = true;
            } else {
                if self.line_buffer.is_empty() && self.pending_command_start.is_none() {
                    self.pending_command_start = Some(self.live_cursor_abs_pos().abs_row);
                }
                self.line_buffer.push(ch);
            }
        }

        if self.line_buffer != self.dismissed_prefix {
            self.dismissed_prefix.clear();
        }
        (recorded_commands, close_palette)
    }

    pub fn suspend_completion_for_navigation(&mut self) {
        self.line_buffer.clear();
        self.suspend_tracking = true;
    }

    pub fn apply_completion(&mut self, leading: &str, command: &str, cursor_abs_row: usize) {
        if self.pending_command_start.is_none() {
            self.pending_command_start = Some(cursor_abs_row);
        }
        self.line_buffer = format!("{leading}{command}");
        self.suspend_tracking = false;
        self.dismissed_prefix.clear();
    }

    pub fn tick_block_close(&mut self) -> bool {
        let Some(last) = self.last_output_at else {
            return false;
        };
        if last.elapsed().as_millis() < 300 {
            return false;
        }
        self.last_output_at = None;
        if !self.alternate_screen() && self.looks_like_prompt() {
            let cursor_abs = self.live_cursor_abs_pos().abs_row;
            self.close_open_block(cursor_abs.saturating_sub(1));
            return true;
        }
        false
    }

    fn begin_block(&mut self, start_row: usize) {
        let id = self.next_block_id;
        self.next_block_id += 1;
        self.blocks.push_back(TerminalBlock {
            id,
            start_row,
            end_row: None,
        });
        while self.blocks.len() > MAX_BLOCKS {
            self.blocks.pop_front();
        }
    }

    fn close_open_block(&mut self, end_row: usize) {
        let Some(last) = self.blocks.back_mut() else {
            return;
        };
        if last.end_row.is_none() {
            last.end_row = Some(end_row.max(last.start_row));
        }
    }

    fn prune_expired_blocks(&mut self) {
        let min_row = self.discarded_rows();
        while let Some(front) = self.blocks.front() {
            if let Some(end) = front.end_row {
                if end < min_row {
                    self.blocks.pop_front();
                    continue;
                }
            }
            break;
        }
    }

    pub fn clear_selection(&mut self) {
        self.selection_anchor = None;
        self.selection_focus = None;
    }

    pub fn normalized_selection(&self) -> Option<(CellPos, CellPos)> {
        let (a, b) = (self.selection_anchor?, self.selection_focus?);
        if a == b {
            return None;
        }
        if a <= b {
            Some((a, b))
        } else {
            Some((b, a))
        }
    }

    pub fn select_visible_cell(&self, vis_row: u16, vis_col: u16) -> CellPos {
        CellPos {
            abs_row: self.top_visible_abs_row() + usize::from(vis_row),
            col: vis_col.min(self.cols),
        }
    }

    fn visible_row_text_with_screen(&self, screen: &Screen, vis_row: u16) -> String {
        let mut out = String::new();
        for col in 0..self.cols {
            if let Some(cell) = screen.cell(vis_row, col) {
                if cell.is_wide_continuation() {
                    continue;
                }
                let text = cell.contents();
                if text.is_empty() {
                    out.push(' ');
                } else {
                    out.push_str(text);
                }
            }
        }
        out.trim_end().to_string()
    }

    pub fn selected_text(&mut self) -> String {
        let Some((start, end)) = self.normalized_selection() else {
            return String::new();
        };
        let prev_offset = self.scroll_offset();
        let sb_len = self.scrollback_len();
        let history_top = self.discarded_rows();
        let max_abs_row = history_top + sb_len + usize::from(self.rows.saturating_sub(1));

        let mut lines = Vec::new();
        for abs_row in start.abs_row..=end.abs_row.min(max_abs_row) {
            let Some(line) = self.read_abs_row_sliced(
                abs_row,
                if abs_row == start.abs_row {
                    start.col
                } else {
                    0
                },
                if abs_row == end.abs_row {
                    end.col
                } else {
                    self.cols
                },
            ) else {
                continue;
            };
            lines.push(line);
        }
        self.set_scrollback(prev_offset);
        lines.join("\n")
    }

    pub fn extract_block_text(&mut self, block_id: u64) -> Option<String> {
        let block = self.blocks.iter().find(|b| b.id == block_id)?.clone();
        let end_row = block
            .end_row
            .unwrap_or_else(|| self.live_cursor_abs_pos().abs_row);
        if end_row < block.start_row {
            return None;
        }
        let prev_offset = self.scroll_offset();
        let mut lines = Vec::new();
        for abs_row in block.start_row..=end_row {
            if let Some(line) = self.read_abs_row_sliced(abs_row, 0, self.cols) {
                lines.push(line);
            }
        }
        self.set_scrollback(prev_offset);

        while lines.first().is_some_and(|l| l.is_empty()) {
            lines.remove(0);
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    fn read_abs_row_sliced(&mut self, abs_row: usize, from_col: u16, to_col: u16) -> Option<String> {
        if self.alternate_screen() {
            let vis_row = u16::try_from(abs_row).ok()?;
            if vis_row >= self.rows {
                return None;
            }
            return Some(self.read_visible_row_sliced(vis_row, from_col, to_col));
        }

        let history_top = self.discarded_rows();
        if abs_row < history_top {
            return None;
        }
        let sb_len = self.scrollback_len();
        let rel = abs_row - history_top;
        let max_total = sb_len + usize::from(self.rows);
        if rel >= max_total {
            return None;
        }
        let live_top = sb_len;
        let vis_row = if rel >= live_top {
            self.parser.screen_mut().set_scrollback(0);
            (rel - live_top) as u16
        } else {
            let needed_offset = live_top - rel;
            self.parser.screen_mut().set_scrollback(needed_offset);
            0
        };
        Some(self.read_visible_row_sliced(vis_row, from_col, to_col))
    }

    fn read_visible_row_sliced(&self, vis_row: u16, from_col: u16, to_col: u16) -> String {
        let screen = self.parser.screen();
        let mut out = String::new();
        let start = from_col.min(self.cols);
        let end = to_col.min(self.cols);
        for col in start..end {
            if let Some(cell) = screen.cell(vis_row, col) {
                if cell.is_wide_continuation() {
                    continue;
                }
                let text = cell.contents();
                if text.is_empty() {
                    out.push(' ');
                } else {
                    out.push_str(text);
                }
            }
        }
        out.trim_end().to_string()
    }

    pub fn visible_blocks(&mut self) -> Vec<VisibleBlockRect> {
        if self.alternate_screen() {
            return Vec::new();
        }
        let top_abs = self.top_visible_abs_row();
        let bottom_abs = top_abs + usize::from(self.rows.saturating_sub(1));
        let live_cursor_row = self.live_cursor_abs_pos().abs_row;

        let block_list: Vec<TerminalBlock> = self.blocks.iter().cloned().collect();
        let mut out = Vec::new();
        for block in block_list {
            let start = block.start_row;
            let raw_end = block.end_row.unwrap_or(live_cursor_row);
            if raw_end < top_abs || start > bottom_abs {
                continue;
            }
            let vis_start = start.max(top_abs);
            let vis_end = raw_end.min(bottom_abs);
            let top_row = (vis_start - top_abs) as u16;
            let height_rows = ((vis_end - vis_start) as u16).saturating_add(1);
            out.push(VisibleBlockRect {
                id: block.id,
                top_row,
                height_rows,
            });
        }
        out
    }

    pub fn render_visible_rows(&self, palette: &TerminalPalette) -> Vec<RenderedRow> {
        let screen = self.parser.screen();
        let top_abs = self.top_visible_abs_row();
        let sel = self.normalized_selection();
        let mut rendered = Vec::with_capacity(usize::from(self.rows));

        for r in 0..self.rows {
            let abs_row = top_abs + usize::from(r);
            let mut spans: Vec<RenderedSpan> = Vec::new();
            let mut cur_span: Option<RenderedSpan> = None;

            for c in 0..self.cols {
                let Some(cell) = screen.cell(r, c) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let selected = sel.is_some_and(|(s, e)| {
                    let pos = CellPos { abs_row, col: c };
                    pos >= s && pos < e
                });

                let mut fg = resolve_color(cell.fgcolor(), palette.foreground, palette);
                let mut bg = resolve_color(cell.bgcolor(), palette.background, palette);
                let mut has_bg = cell.bgcolor() != Color::Default;

                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                    has_bg = true;
                }
                if cell.dim() {
                    fg = blend_dim(fg, bg);
                }
                if selected {
                    bg = blend_rgba(bg, palette.selection_rgba);
                    has_bg = true;
                }

                let is_wide = cell.is_wide();
                let ch_str = cell.contents();
                let display_ch = if ch_str.is_empty() { " " } else { ch_str };
                let width_cols = if is_wide { 2 } else { 1 };
                let isolated_glyph = is_wide || !display_ch.is_ascii();

                // Handle invisible default-background spaces:
                // Merge a single space between two identical-style ASCII words to cut UI nodes,
                // but break on 2+ spaces or trailing spaces so columns (`ls`, tables) snap to grid.
                if display_ch == " " && !has_bg && !cell.underline() && !selected {
                    let merge_single_space = cur_span.as_ref().is_some_and(|prev| {
                        !prev.is_wide
                            && prev.x_col + prev.width_cols == c
                            && prev.fg == fg
                            && prev.bg == bg
                            && prev.has_bg == has_bg
                            && prev.bold == cell.bold()
                            && prev.italic == cell.italic()
                            && prev.underline == cell.underline()
                    }) && (c + 1 < self.cols)
                        && screen.cell(r, c + 1).is_some_and(|next_cell| {
                            if next_cell.is_wide() || next_cell.is_wide_continuation() {
                                return false;
                            }
                            let next_str = next_cell.contents();
                            if next_str.is_empty() || next_str == " " || !next_str.is_ascii() {
                                return false;
                            }
                            let next_selected = sel.is_some_and(|(s, e)| {
                                let pos = CellPos {
                                    abs_row,
                                    col: c + 1,
                                };
                                pos >= s && pos < e
                            });
                            let mut next_fg =
                                resolve_color(next_cell.fgcolor(), palette.foreground, palette);
                            let mut next_bg =
                                resolve_color(next_cell.bgcolor(), palette.background, palette);
                            let mut next_has_bg = next_cell.bgcolor() != Color::Default;
                            if next_cell.inverse() {
                                std::mem::swap(&mut next_fg, &mut next_bg);
                                next_has_bg = true;
                            }
                            if next_cell.dim() {
                                next_fg = blend_dim(next_fg, next_bg);
                            }
                            !next_selected
                                && !next_has_bg
                                && next_fg == fg
                                && next_cell.bold() == cell.bold()
                                && next_cell.italic() == cell.italic()
                                && !next_cell.underline()
                        });

                    if merge_single_space {
                        if let Some(prev) = cur_span.as_mut() {
                            prev.text.push(' ');
                            prev.width_cols += 1;
                        }
                    } else if let Some(prev) = cur_span.take() {
                        spans.push(prev);
                    }
                    continue;
                }

                if isolated_glyph {
                    if let Some(prev) = cur_span.take() {
                        spans.push(prev);
                    }
                    spans.push(RenderedSpan {
                        x_col: c,
                        width_cols,
                        text: display_ch.to_string(),
                        fg,
                        bg,
                        has_bg,
                        bold: cell.bold(),
                        italic: cell.italic(),
                        underline: cell.underline(),
                        is_wide: true,
                    });
                    continue;
                }

                let can_merge = cur_span.as_ref().is_some_and(|prev| {
                    !prev.is_wide
                        && prev.x_col + prev.width_cols == c
                        && prev.fg == fg
                        && prev.bg == bg
                        && prev.has_bg == has_bg
                        && prev.bold == cell.bold()
                        && prev.italic == cell.italic()
                        && prev.underline == cell.underline()
                });

                if can_merge {
                    if let Some(prev) = cur_span.as_mut() {
                        prev.text.push_str(display_ch);
                        prev.width_cols += width_cols;
                    }
                } else {
                    if let Some(prev) = cur_span.take() {
                        spans.push(prev);
                    }
                    cur_span = Some(RenderedSpan {
                        x_col: c,
                        width_cols,
                        text: display_ch.to_string(),
                        fg,
                        bg,
                        has_bg,
                        bold: cell.bold(),
                        italic: cell.italic(),
                        underline: cell.underline(),
                        is_wide: false,
                    });
                }
            }

            if let Some(last) = cur_span {
                spans.push(last);
            }
            rendered.push(RenderedRow { row_idx: r, spans });
        }
        rendered
    }
}

fn resolve_color(color: Color, default: RgbColor, palette: &TerminalPalette) -> RgbColor {
    match color {
        Color::Default => default,
        Color::Rgb(r, g, b) => RgbColor::new(r, g, b),
        Color::Idx(idx) => {
            if idx < 16 {
                palette.ansi_16[usize::from(idx)]
            } else if idx < 232 {
                let n = idx - 16;
                const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
                RgbColor::new(
                    LEVELS[usize::from(n / 36)],
                    LEVELS[usize::from((n % 36) / 6)],
                    LEVELS[usize::from(n % 6)],
                )
            } else {
                let v = 8 + (idx - 232) * 10;
                RgbColor::new(v, v, v)
            }
        }
    }
}

fn blend_dim(fg: RgbColor, bg: RgbColor) -> RgbColor {
    RgbColor::new(
        ((u16::from(fg.0) + u16::from(bg.0)) / 2) as u8,
        ((u16::from(fg.1) + u16::from(bg.1)) / 2) as u8,
        ((u16::from(fg.2) + u16::from(bg.2)) / 2) as u8,
    )
}

fn blend_rgba(base: RgbColor, overlay: [u8; 4]) -> RgbColor {
    let a = u16::from(overlay[3]);
    let inv = 255 - a;
    RgbColor::new(
        ((u16::from(base.0) * inv + u16::from(overlay[0]) * a) / 255) as u8,
        ((u16::from(base.1) * inv + u16::from(overlay[1]) * a) / 255) as u8,
        ((u16::from(base.2) * inv + u16::from(overlay[2]) * a) / 255) as u8,
    )
}

/// Converts a Slint/UI key event into the exact ANSI byte sequence expected by SSH PTYs.
pub fn encode_key_bytes(
    text: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    application_cursor: bool,
) -> Option<Vec<u8>> {
    // Handle control characters & Slint private-use key constants (`\u{F700}`.. etc.)
    let mut chars = text.chars();
    if let Some(first) = chars.next() {
        if chars.next().is_none() {
            // Slint special keys from Key enum / key_pressed text
            if let Some(seq) = encode_special_char(first, ctrl, alt, shift, application_cursor) {
                return if seq.is_empty() { None } else { Some(seq) };
            }
            if ctrl {
                if let Some(ctrl_byte) = encode_ctrl_char(first) {
                    if alt {
                        return Some(vec![0x1b, ctrl_byte]);
                    }
                    return Some(vec![ctrl_byte]);
                }
            }
            if alt && !first.is_control() {
                let mut out = vec![0x1b];
                let mut buf = [0u8; 4];
                out.extend_from_slice(first.encode_utf8(&mut buf).as_bytes());
                return Some(out);
            }
        }
    }

    if text.is_empty() {
        return None;
    }
    Some(text.as_bytes().to_vec())
}

fn encode_ctrl_char(ch: char) -> Option<u8> {
    let lower = ch.to_ascii_lowercase();
    match lower {
        'a'..='z' => Some((lower as u8) - b'a' + 1),
        '@' | ' ' => Some(0x00),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' | '/' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}

fn modifier_param(ctrl: bool, alt: bool, shift: bool) -> Option<u8> {
    let code = 1
        + u8::from(shift)
        + if alt { 2 } else { 0 }
        + if ctrl { 4 } else { 0 };
    if code > 1 {
        Some(code)
    } else {
        None
    }
}

/// Encodes Slint's built-in `Key` string representation (`i_slint_common::key_codes`).
/// Returns `Some(vec![])` for bare modifier presses so callers know to ignore them,
/// and `Some(bytes)` for functional / navigation / F1-F12 keys.
fn encode_special_char(
    ch: char,
    ctrl: bool,
    alt: bool,
    shift: bool,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    // Bare modifier keys must not produce terminal bytes.
    if matches!(
        ch,
        '\u{0010}'
            | '\u{0011}'
            | '\u{0012}'
            | '\u{0013}'
            | '\u{0014}'
            | '\u{0015}'
            | '\u{0016}'
            | '\u{0017}'
            | '\u{0018}'
    ) {
        return Some(Vec::new());
    }

    let m = modifier_param(ctrl, alt, shift);
    let csi_letter = |final_byte: char, app_prefix: char| -> Vec<u8> {
        if let Some(code) = m {
            format!("\x1b[1;{code}{final_byte}").into_bytes()
        } else if app_cursor {
            format!("\x1b{app_prefix}{final_byte}").into_bytes()
        } else {
            format!("\x1b[{final_byte}").into_bytes()
        }
    };
    let tilde = |num: u8| -> Vec<u8> {
        if let Some(code) = m {
            format!("\x1b[{num};{code}~").into_bytes()
        } else {
            format!("\x1b[{num}~").into_bytes()
        }
    };
    let ss3_or_mod = |final_byte: char| -> Vec<u8> {
        if let Some(code) = m {
            format!("\x1b[1;{code}{final_byte}").into_bytes()
        } else {
            format!("\x1bO{final_byte}").into_bytes()
        }
    };

    match ch {
        '\r' | '\n' => Some(b"\r".to_vec()),
        '\u{0008}' => Some(if alt { vec![0x1b, 0x7f] } else { vec![0x7f] }), // Backspace
        '\u{0009}' => Some(if shift {
            b"\x1b[Z".to_vec()
        } else {
            b"\t".to_vec()
        }),
        '\u{0019}' => Some(b"\x1b[Z".to_vec()), // Backtab
        '\u{001b}' => Some(vec![0x1b]),         // Escape
        '\u{F700}' => Some(csi_letter('A', 'O')), // UpArrow
        '\u{F701}' => Some(csi_letter('B', 'O')), // DownArrow
        '\u{F702}' => Some(csi_letter('D', 'O')), // LeftArrow
        '\u{F703}' => Some(csi_letter('C', 'O')), // RightArrow
        '\u{F704}' => Some(ss3_or_mod('P')),    // F1
        '\u{F705}' => Some(ss3_or_mod('Q')),    // F2
        '\u{F706}' => Some(ss3_or_mod('R')),    // F3
        '\u{F707}' => Some(ss3_or_mod('S')),    // F4
        '\u{F708}' => Some(tilde(15)),          // F5
        '\u{F709}' => Some(tilde(17)),          // F6
        '\u{F70A}' => Some(tilde(18)),          // F7
        '\u{F70B}' => Some(tilde(19)),          // F8
        '\u{F70C}' => Some(tilde(20)),          // F9
        '\u{F70D}' => Some(tilde(21)),          // F10
        '\u{F70E}' => Some(tilde(23)),          // F11
        '\u{F70F}' => Some(tilde(24)),          // F12
        '\u{F727}' => Some(tilde(2)),           // Insert
        '\u{007f}' => Some(tilde(3)),           // Delete
        '\u{F729}' => Some(csi_letter('H', 'O')), // Home
        '\u{F72B}' => Some(csi_letter('F', 'O')), // End
        '\u{F72C}' => Some(tilde(5)),           // PageUp
        '\u{F72D}' => Some(tilde(6)),           // PageDown
        _ => None,
    }
}

pub fn encode_bracketed_paste(text: &str, bracketed: bool) -> Vec<u8> {
    if bracketed {
        let mut out = Vec::with_capacity(text.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(text.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        text.replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::CHROME_DARK_TERM;

    #[test]
    fn renders_ansi_colored_text_and_wide_cjk_spans() {
        let mut emu = TerminalEmulator::new(40, 10);
        emu.process_bytes("\x1b[32mOK\x1b[0m 中文\r\n".as_bytes());
        let rows = emu.render_visible_rows(&CHROME_DARK_TERM);
        let spans = &rows[0].spans;
        assert_eq!(spans[0].text, "OK");
        assert_eq!(spans[0].fg, CHROME_DARK_TERM.ansi_16[2]);
        assert!(spans.iter().any(|s| s.is_wide && s.text == "中" && s.x_col == 3));
        assert!(spans.iter().any(|s| s.is_wide && s.text == "文" && s.x_col == 5));
    }

    #[test]
    fn tracks_command_blocks_and_extracts_text() {
        let mut emu = TerminalEmulator::new(60, 12);
        emu.process_bytes(b"root@box:~# ");
        emu.track_user_input("uname -a\r");
        emu.process_bytes(b"uname -a\r\nLinux prod 6.1\r\nroot@box:~# ");
        assert_eq!(emu.blocks.len(), 1);
        let id = emu.blocks[0].id;
        let text = emu.extract_block_text(id).unwrap();
        assert!(text.contains("uname -a"));
        assert!(text.contains("Linux prod 6.1"));
    }

    #[test]
    fn selects_text_across_lines() {
        let mut emu = TerminalEmulator::new(40, 6);
        emu.process_bytes(b"hello world\r\nsecond line");
        emu.selection_anchor = Some(CellPos { abs_row: 0, col: 6 });
        emu.selection_focus = Some(CellPos { abs_row: 1, col: 6 });
        assert_eq!(emu.selected_text(), "world\nsecond");
    }

    #[test]
    fn merges_single_space_prose_and_splits_multi_space_columns() {
        let mut emu = TerminalEmulator::new(60, 6);
        emu.process_bytes("Welcome to Alpine!\r\ncol1      col2\r\n● active".as_bytes());
        let rows = emu.render_visible_rows(&CHROME_DARK_TERM);
        assert_eq!(rows[0].spans.len(), 1);
        assert_eq!(rows[0].spans[0].text, "Welcome to Alpine!");
        assert_eq!(rows[0].spans[0].width_cols, 18);

        assert_eq!(rows[1].spans.len(), 2);
        assert_eq!(rows[1].spans[0].text, "col1");
        assert_eq!(rows[1].spans[0].x_col, 0);
        assert_eq!(rows[1].spans[1].text, "col2");
        assert_eq!(rows[1].spans[1].x_col, 10);

        // Non-ASCII narrow symbol `●` is isolated to 1 grid column so `active` stays at col 2
        assert_eq!(rows[2].spans[0].text, "●");
        assert_eq!(rows[2].spans[0].width_cols, 1);
        assert!(rows[2].spans[0].is_wide);
        assert_eq!(rows[2].spans[1].text, "active");
        assert_eq!(rows[2].spans[1].x_col, 2);
    }

    #[test]
    fn creates_blocks_even_after_password_named_files_and_arrow_keys() {
        let mut emu = TerminalEmulator::new(80, 12);
        emu.process_bytes(b"web-01:~# ");
        emu.track_user_input("ls\r");
        emu.process_bytes(
            b"ls\r\naccess.log  certs  db-password.txt  app.conf\r\nweb-01:~# ",
        );
        assert!(!emu.is_password_prompt());

        // Second `ls` via UpArrow (`\x1b[A`) + Enter
        let (recorded_arrow, _) = emu.track_user_input("\x1b[A");
        assert!(recorded_arrow.is_empty());
        assert!(emu.line_buffer.is_empty());
        emu.process_bytes(b"ls");
        emu.track_user_input("\r");
        emu.process_bytes(
            b"\r\naccess.log  certs  db-password.txt  app.conf\r\nweb-01:~# ",
        );
        assert_eq!(emu.blocks.len(), 2);

        // Command whose argument itself contains "password" (`cat db-password.txt`)
        emu.track_user_input("cat db-password.txt");
        emu.process_bytes(b"cat db-password.txt");
        assert!(!emu.is_password_prompt());
        emu.track_user_input("\r");
        assert_eq!(emu.blocks.len(), 3);

        // Real password prompt MUST still be detected and NOT open a command block
        emu.process_bytes(b"\r\n[sudo] password for root: ");
        assert!(emu.is_password_prompt());
        emu.track_user_input("s3cr3t\r");
        assert_eq!(emu.blocks.len(), 3);
    }
}
