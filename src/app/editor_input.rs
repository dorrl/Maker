use super::*;
use std::sync::Mutex;

struct LineClipboard {
    sequence: u32,
    private_text: Option<String>,
}

static LINE_CLIPBOARD: Mutex<Option<LineClipboard>> = Mutex::new(None);

fn line_clipboard_text(window: Handle) -> Option<String> {
    let clipboard = LINE_CLIPBOARD
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let copied = clipboard.as_ref()?;
    if copied.sequence != clipboard_sequence() {
        return None;
    }
    if let Some(text) = &copied.private_text {
        return Some(text.clone());
    }
    let text = clipboard_text(window)?;
    (copied.sequence == clipboard_sequence()).then_some(text)
}

pub(super) fn clear_line_clipboard() {
    LINE_CLIPBOARD
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take();
}

impl App {
    pub(super) fn editor_line_clipboard(&mut self, editor: Handle, key: i32) -> bool {
        let Some(index) = self.active else {
            return false;
        };
        let doc = &self.documents[index];
        let pretty = doc
            .data_view
            .as_ref()
            .and_then(data_view::View::pretty_editor)
            == Some(editor);
        if (!pretty && self.editor() != Some(editor)) || (key != 0x43 && editor_read_only(editor)) {
            return false;
        }
        let caret = selection(editor);
        if caret.start != caret.end {
            if key != 0x56 {
                clear_line_clipboard();
            }
            return false;
        }
        let Some(line) = editor_paragraph_range(editor, caret.start) else {
            return false;
        };
        if key == 0x56 {
            let Some(text) = line_clipboard_text(self.window) else {
                return false;
            };
            let text = text.replace("\r\n", "\n");
            self.replace_clipboard_line(index, editor, pretty, line.start, line.start, &text);
            let position = caret.start + text.encode_utf16().count() as i32;
            select(editor, position, position);
            return true;
        }
        let mut text = editor_range(editor, line.start, line.end).replace('\n', "\r\n");
        if !text.ends_with("\r\n") {
            text.push_str("\r\n");
        }
        let copied = try_copy_text(self.window, &text);
        *LINE_CLIPBOARD
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(LineClipboard {
            sequence: clipboard_sequence(),
            private_text: (!copied).then_some(text),
        });
        if key == 0x58 {
            // Cutting the last line also removes its preceding separator.
            let start = if line.end == editor_size(editor) as i32
                && (line.start == line.end || !editor_line_break_before(editor, line.end))
            {
                (line.start - 1).max(0)
            } else {
                line.start
            };
            self.replace_clipboard_line(index, editor, pretty, start, line.end, "");
        }
        true
    }

    fn replace_clipboard_line(
        &mut self,
        index: usize,
        editor: Handle,
        pretty: bool,
        start: i32,
        end: i32,
        text: &str,
    ) {
        self.documents[index].auto_pairs.clear();
        send(editor, EM_STOPGROUPTYPING, 0, 0);
        select(editor, start, end);
        replace_selection(editor, text);
        send(editor, EM_STOPGROUPTYPING, 0, 0);
        if pretty {
            self.pretty_changed(editor);
        } else {
            self.changed(editor);
        }
        self.update_caret_status();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Indentation {
    pub width: usize,
    tabs: bool,
}

impl Indentation {
    pub(super) fn detect(source: &str, fallback: usize) -> Option<Self> {
        let mut levels = [0; 9];
        let mut steps = [0; 9];
        let (mut spaces, mut tabs) = (0, 0);
        let mut previous = None;
        for line in source.lines().take(4000) {
            let indent = leading_indent(line);
            if indent.len() == line.len() {
                continue;
            }
            if indent.starts_with('\t') {
                tabs += 1;
                previous = None;
            } else if !indent.contains('\t') {
                let level = indent.len();
                spaces += usize::from(level > 0);
                if (1..levels.len()).contains(&level) {
                    levels[level] += 1;
                }
                if let Some(last) = previous {
                    let difference = level.abs_diff(last);
                    if (1..steps.len()).contains(&difference) {
                        steps[difference] += 1;
                    }
                }
                previous = Some(level);
            }
        }
        if spaces == 0 && tabs == 0 {
            return None;
        }
        let default = Self::fallback(fallback).width;
        let width = (1..=8)
            .filter(|&width| steps[width] > 0 || levels[width] > 0)
            .max_by_key(|&width| (steps[width] * 2 + levels[width], width == default, width))
            .unwrap_or(default);
        Some(Self {
            width,
            tabs: tabs > spaces,
        })
    }

    fn fallback(spaces: usize) -> Self {
        Self {
            width: if spaces == 0 { 4 } else { spaces },
            tabs: spaces == 0,
        }
    }

    pub(super) fn unit(self) -> &'static str {
        if self.tabs {
            "\t"
        } else {
            &"        "[..self.width]
        }
    }

    fn column(self, text: &str) -> usize {
        text.chars().fold(0, |column, ch| {
            column
                + if ch == '\t' {
                    self.width - column % self.width
                } else {
                    1
                }
        })
    }

    fn to_column(self, mut current: usize, target: usize) -> String {
        let mut value = String::new();
        if self.tabs {
            while current + (self.width - current % self.width) <= target {
                current += self.width - current % self.width;
                value.push('\t');
            }
        }
        value.push_str(&" ".repeat(target.saturating_sub(current)));
        value
    }

    fn outdent(self, line: &str) -> usize {
        if line.starts_with('\t') {
            1
        } else {
            line.bytes()
                .take_while(|&byte| byte == b' ')
                .take(self.width)
                .count()
        }
    }
}

impl Document {
    pub(super) fn indentation(&self, fallback: usize) -> Indentation {
        self.indent
            .unwrap_or_else(|| Indentation::fallback(fallback))
    }
}

fn leading_indent(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

fn previous_indent(editor: Handle, line_start: i32) -> String {
    let previous = editor_range(editor, (line_start - 8192).max(0), (line_start - 1).max(0));
    previous
        .rsplit('\n')
        .find(|line| !line.trim().is_empty())
        .map(leading_indent)
        .unwrap_or_default()
        .to_owned()
}

pub(super) struct Pair {
    range: TextAnchor,
    opening: char,
    closing: char,
}

impl Pair {
    fn at(&self, editor: Handle, caret: i32) -> Option<Selection> {
        let range = self.range.bounds()?;
        if !(range.start < caret && caret < range.end)
            || !editor_range(editor, range.start, range.start + 1).starts_with(self.opening)
            || !editor_range(editor, range.end - 1, range.end).starts_with(self.closing)
        {
            return None;
        }
        Some(range)
    }
}

fn closing(ch: char) -> Option<char> {
    Some(match ch {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '\'' | '"' | '`' => ch,
        _ => return None,
    })
}

impl App {
    pub(super) fn skip_auto_pair(&mut self, editor: Handle) -> bool {
        let Some(index) = self.active.filter(|&index| {
            self.documents[index].editor == editor && self.documents[index].source_visible()
        }) else {
            return false;
        };
        let caret = selection(editor);
        if caret.start != caret.end {
            return false;
        }
        let pairs = &mut self.documents[index].auto_pairs;
        let Some(pair) = pairs.iter().rposition(|pair| {
            pair.at(editor, caret.start)
                .is_some_and(|range| range.end == caret.start + 1)
        }) else {
            return false;
        };
        pairs.remove(pair);
        self.dismiss_completion();
        select(editor, caret.start + 1, caret.start + 1);
        send(editor, EM_SCROLLCARET, 0, 0);
        self.update_caret_status();
        true
    }

    pub(super) fn indent_key(&mut self, editor: Handle, newline: bool, outdent: bool) -> bool {
        let index = self.active.unwrap();
        if editor_read_only(editor) {
            return false;
        }
        let selected = selection(editor);
        let Some((_, start)) = editor_paragraph(editor, selected.start) else {
            return false;
        };
        let fallback = self.settings.spaces;
        if self.documents[index].indent.is_none() {
            let sample = editor_range(editor, 0, editor_size(editor).min(16_384) as i32);
            self.documents[index].indent = Indentation::detect(&sample, fallback);
            if let (Some(indent), Some(palette)) = (self.documents[index].indent, PAINT.get()) {
                let modified = send(editor, EM_GETMODIFY, 0, 0);
                if let Some(hold) = pause_formatting(editor) {
                    hold.set_tab_width(palette.editor_space_points * indent.width as f32);
                    send(editor, EM_SETMODIFY, usize::from(modified != 0), 0);
                    drop(hold);
                    repaint(editor);
                }
            }
        }
        let style = self.documents[index].indentation(fallback);
        if newline {
            let before = editor_range(editor, start, selected.start);
            let prefix = if before.is_empty() {
                previous_indent(editor, start)
            } else {
                leading_indent(&before).to_owned()
            };
            let tail = before.trim_end();
            let closer = match tail.chars().last() {
                Some('{') => Some('}'),
                Some('[') => Some(']'),
                Some('(') => Some(')'),
                _ => None,
            };
            let deeper = closer.is_some()
                || self.documents[index].language == Language::Python && tail.ends_with(':');
            let mut value = format!("\n{prefix}");
            if deeper {
                value.push_str(style.unit());
            }
            let landing = selected.start + value.encode_utf16().count() as i32;
            let paired = closer.is_some_and(|ch| {
                selected.start == selected.end
                    && editor_range(editor, selected.end, selected.end + 1).starts_with(ch)
            });
            if paired {
                value.push('\n');
                value.push_str(&prefix);
            }
            self.insert(editor, &value);
            if paired {
                select(editor, landing, landing);
                send(editor, EM_SCROLLCARET, 0, 0);
                self.update_caret_status();
            }
            return true;
        }
        if selected.start == selected.end {
            if outdent {
                let line = editor_range(
                    editor,
                    start,
                    (start + style.width as i32).min(editor_size(editor) as i32),
                );
                let removed = style.outdent(&line) as i32;
                if removed > 0 {
                    select(editor, start, start + removed);
                    self.insert(editor, "");
                    let caret = (selected.start - removed).max(start);
                    select(editor, caret, caret);
                    self.update_caret_status();
                }
            } else {
                let before = editor_range(editor, start, selected.start);
                let column = style.column(&before);
                let matching = if before == leading_indent(&before) {
                    style.column(&previous_indent(editor, start))
                } else {
                    0
                };
                let target = if matching > column {
                    matching
                } else {
                    column + style.width - column % style.width
                };
                self.insert(editor, &style.to_column(column, target));
            }
            return true;
        }
        let mut end = selected.end;
        if let Some((_, last_start)) = editor_paragraph(editor, end)
            && last_start < end
        {
            end = end.max((last_start + style.width as i32).min(editor_size(editor) as i32));
            let extra = editor_range(editor, selected.end, end);
            end = selected.end
                + extra
                    .bytes()
                    .take_while(|&ch| ch == b' ' || ch == b'\t')
                    .count() as i32;
        }
        let original = editor_range(editor, start, end);
        let mut value = String::with_capacity(original.len());
        for line in original.split_inclusive('\n') {
            if outdent {
                value.push_str(&line[style.outdent(line)..]);
            } else {
                value.push_str(style.unit());
                value.push_str(line);
            }
        }
        if value != original {
            select(editor, start, end);
            self.insert(editor, &value);
            select(editor, start, start + value.encode_utf16().count() as i32);
            self.update_caret_status();
        }
        true
    }

    fn html_abbreviation(&self, editor: Handle) -> Option<chrome::Suggestions> {
        let doc = self
            .active
            .map(|index| &self.documents[index])
            .filter(|doc| {
                doc.editor == editor && doc.source_visible() && doc.language == Language::Html
            })?;
        if doc.is_preview() || editor_read_only(editor) {
            return None;
        }
        let caret = selection(editor);
        if caret.start != caret.end {
            return None;
        }
        let (_, start) = editor_paragraph(editor, caret.start)?;
        if caret.start - start > 4096 {
            return None;
        }
        if editor_range(editor, caret.start, caret.start + 1).starts_with(|ch: char| {
            ch.is_alphanumeric() || matches!(ch, '_' | '-' | '#' | '.' | '*')
        }) {
            return None;
        }
        let line = editor_range(editor, start, caret.start);
        let expansion = text::emmet::expand(&line, doc.indentation(self.settings.spaces).unit())?;
        let from = start + text::wide_offset(&line, expansion.start);
        Some(chrome::Suggestions {
            editor,
            caret: caret.start,
            range: Selection {
                start: from,
                end: caret.start,
            },
            candidates: vec![text::completion::Candidate {
                label: line[expansion.start..].to_owned(),
                kind: text::completion::Kind::Emmet,
                insert: expansion.html,
                caret: expansion.caret,
            }],
        })
    }

    pub(super) fn html_suggestions(&self, editor: Handle) -> Option<chrome::Suggestions> {
        let suggestions = self.html_abbreviation(editor)?;
        let name = suggestions.candidates[0].label.as_str();
        if name.contains(['.', '#', '>', '+', '*', ':', '!']) || text::emmet::common_tag(name) {
            Some(suggestions)
        } else {
            None
        }
    }

    pub(super) fn expand_html(&mut self, editor: Handle) -> bool {
        let Some(mut suggestions) = self.html_abbreviation(editor) else {
            return false;
        };
        let expansion = suggestions.candidates.pop().unwrap();
        let caret_after =
            suggestions.range.start + text::wide_offset(&expansion.insert, expansion.caret);
        self.dismiss_completion();
        select(editor, suggestions.range.start, suggestions.range.end);
        self.insert(editor, &expansion.insert);
        select(editor, caret_after, caret_after);
        send(editor, EM_SCROLLCARET, 0, 0);
        self.update_caret_status();
        true
    }

    pub(super) fn pair_character(&mut self, editor: Handle, ch: char) -> bool {
        let close = closing(ch);
        if close.is_none() && !matches!(ch, ')' | ']' | '}' | '\u{8}' | '\u{7f}') {
            return false;
        }
        let Some(index) = self.active.filter(|&idx| {
            let doc = &self.documents[idx];
            doc.editor == editor && doc.source_visible() && !doc.is_preview()
        }) else {
            return false;
        };
        if editor_read_only(editor) {
            return false;
        }
        let selected = selection(editor);
        let pairs = &mut self.documents[index].auto_pairs;
        pairs.retain(|pair| pair.at(editor, selected.start).is_some());
        if selected.start == selected.end
            && let Some((pair, range)) = pairs.iter().enumerate().rev().find_map(|(idx, pair)| {
                let range = pair.at(editor, selected.start)?;
                let at_end = selected.start + 1 == range.end;
                let remove_empty =
                    matches!(ch, '\u{8}' | '\u{7f}') && selected.start == range.start + 1;
                (at_end && (ch == pair.closing || remove_empty)).then_some((idx, range))
            })
        {
            pairs.remove(pair);
            self.dismiss_completion();
            if matches!(ch, '\u{8}' | '\u{7f}') {
                select(editor, range.start, range.end);
                self.insert(editor, "");
            } else {
                select(editor, range.end, range.end);
                self.update_caret_status();
            }
            return true;
        }
        let Some(close) = close else {
            return false;
        };
        if selected.start == selected.end {
            let before = editor_range(editor, (selected.start - 1).max(0), selected.start);
            let after = editor_range(editor, selected.end, selected.end + 1);
            let word = |ch: char| ch.is_alphanumeric() || ch == '_';
            if after.starts_with(word) || ch == close && before.ends_with(|c| word(c) || c == '\\')
            {
                return false;
            }
        }
        let inside = editor_range(editor, selected.start, selected.end);
        let expanded = format!("{ch}{inside}{close}");
        self.dismiss_completion();
        self.insert(editor, &expanded);
        select(editor, selected.start + 1, selected.end + 1);
        if let Some(range) = anchor_text(editor, selected.start, selected.end + 2) {
            self.documents[index].auto_pairs.push(Pair {
                range,
                opening: ch,
                closing: close,
            });
        }
        self.update_caret_status();
        true
    }
}

#[cfg(test)]
#[test]
fn native_clipboard_uses_logical_lines_and_cut_is_undoable() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerLineClipboardTest";
    setup(class, window_proc)?;
    chrome::register()?;
    let window = main_window(class)?;
    let result = (|| {
        let mut app = App::new(window)?;
        let line = "한🙂 wrapped text ".repeat(20);
        let source = format!("first\n{line}\nlast");
        app.add_document(None, "clipboard.txt".into(), &source, Encoding::default())?;
        let editor = app.editor().unwrap();
        let ctrl = KeyModifiers {
            ctrl: true,
            shift: false,
            alt: false,
        };
        place(editor, 0, 0, 100, 160);
        let middle = 6 + 120;
        select(editor, middle, middle);
        assert_eq!(
            editor_range(
                editor,
                6,
                editor_paragraph_range(editor, middle).unwrap().end
            ),
            format!("{line}\n")
        );
        assert!(app.keyboard(editor, 0x43, ctrl));
        assert_eq!(
            line_clipboard_text(window).as_deref(),
            Some(format!("{line}\r\n").as_str())
        );
        assert_eq!(selection(editor).start, middle);
        select(editor, 2, 2);
        assert!(app.keyboard(editor, 0x56, ctrl));
        assert_eq!(editor_text(editor), format!("{line}\n{source}"));
        assert!(app.keyboard(editor, 0x5a, ctrl));
        assert_eq!(editor_text(editor), source);
        let end = editor_size(editor) as i32;
        select(editor, end, end);
        assert!(app.keyboard(editor, 0x58, ctrl));
        assert_eq!(line_clipboard_text(window).as_deref(), Some("last\r\n"));
        assert_eq!(editor_text(editor), format!("first\n{line}"));
        assert!(app.keyboard(editor, 0x5a, ctrl));
        assert_eq!(editor_text(editor), source);
        Ok(())
    })();
    clear_line_clipboard();
    unsafe { DestroyWindow(window) };
    result
}

#[cfg(test)]
#[test]
fn native_editor_tab_expands_html_and_pairs_preserve_the_caret() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerEditorInputTest";
    setup(class, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    let window = main_window(class)?;
    let mut app = App::new(window)?;
    let short = "  ul>li*3>a";
    app.add_document(
        Some(PathBuf::from("short.html")),
        "short.html".into(),
        short,
        Encoding::default(),
    )?;
    let editor = app.editor().unwrap();
    let end = editor_size(editor) as i32;
    select(editor, end, end);
    let alt = KeyModifiers {
        alt: true,
        ..KeyModifiers::default()
    };
    assert!(!app.keyboard(editor, 9, alt));
    assert_eq!(editor_text(editor), short);
    assert!(app.keyboard(editor, 9, KeyModifiers::default()));
    let expanded = editor_text(editor);
    assert_eq!(expanded.matches("<a href=\"\">").count(), 3);
    let caret = selection(editor);
    assert_eq!(caret.start, caret.end);
    assert_eq!(editor_range(editor, caret.end, caret.end + 4), "</a>");
    send(editor, EM_UNDO, 0, 0);
    assert_eq!(editor_text(editor), short);

    app.add_document(
        Some(PathBuf::from("completion.html")),
        "completion.html".into(),
        "<body>\n  .class",
        Encoding::default(),
    )?;
    let editor = app.editor().unwrap();
    let end = editor_size(editor) as i32;
    select(editor, end, end);
    let suggestions = app.html_suggestions(editor).unwrap();
    assert_eq!(suggestions.candidates[0].label, ".class");
    assert_eq!(
        suggestions.candidates[0].kind,
        text::completion::Kind::Emmet
    );
    app.complete(false);
    assert_eq!(app.suggestion_editor(), Some(editor));
    assert!(app.keyboard(editor, 13, KeyModifiers::default()));
    assert_eq!(editor_text(editor), "<body>\n  .class\n  ");
    send(editor, EM_UNDO, 0, 0);
    let end = editor_size(editor) as i32;
    select(editor, end, end);
    app.complete(false);
    assert!(app.keyboard(editor, 9, KeyModifiers::default()));
    assert_eq!(editor_text(editor), "<body>\n  <div class=\"class\"></div>");

    app.new_document()?;
    let editor = app.editor().unwrap();
    assert!(app.pair_character(editor, '('));
    assert_eq!(editor_text(editor), "()");
    assert_eq!(selection(editor).start, 1);
    assert!(app.pair_character(editor, '['));
    assert!(app.keyboard(editor, 8, KeyModifiers::default()));
    assert_eq!(editor_text(editor), "()");
    app.insert(editor, "한😀");
    assert!(
        app.pair_character(editor, ')'),
        "type through the tracked closing character"
    );
    assert_eq!(editor_text(editor), "(한😀)");
    assert_eq!(selection(editor).start, 5);
    assert!(app.pair_character(editor, '\''));
    assert_eq!(editor_text(editor), "(한😀)''");
    assert!(app.keyboard(editor, 0x2e, KeyModifiers::default()));
    assert_eq!(editor_text(editor), "(한😀)");

    set_editor_text(editor, "()");
    select(editor, 1, 1);
    assert!(
        !app.pair_character(editor, '\u{8}'),
        "a preexisting pair was never inserted by the editor"
    );
    unsafe { DestroyWindow(window) };
    Ok(())
}

#[cfg(test)]
#[test]
fn native_indent_keys_use_the_files_indentation_and_skip_auto_pairs() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerIndentKeysTest";
    setup(class, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    let window = main_window(class)?;
    let mut app = App::new(window)?;
    app.settings.spaces = 4;
    app.settings.font = "Consolas".into();
    app.apply_preferences();
    let source = "root\n   first\n      second\n";
    app.add_document(None, "Three spaces".into(), source, Encoding::default())?;
    let editor = app.editor().unwrap();
    let end = editor_size(editor) as i32;
    select(editor, end, end);
    assert_eq!(app.documents[0].indentation(4).width, 3);
    assert!(app.keyboard(editor, 9, KeyModifiers::default()));
    assert!(editor_text(editor).ends_with("\n      "));
    assert!(app.keyboard(
        editor,
        9,
        KeyModifiers {
            shift: true,
            ..KeyModifiers::default()
        }
    ));
    assert!(editor_text(editor).ends_with("\n   "));
    assert!(app.keyboard(editor, 13, KeyModifiers::default()));
    assert!(editor_text(editor).ends_with("\n   \n   "));

    app.add_document(None, "Tabs".into(), "root\n\tvalue\n", Encoding::default())?;
    let editor = app.editor().unwrap();
    let end = editor_size(editor) as i32;
    select(editor, end, end);
    assert!(app.keyboard(editor, 9, KeyModifiers::default()));
    assert!(editor_text(editor).ends_with("\n\t"));
    assert!(app.pair_character(editor, '{'));
    assert!(app.keyboard(editor, 13, KeyModifiers::default()));
    assert!(editor_text(editor).ends_with("\t{\n\t\t\n\t}"));
    let end = editor_size(editor) as i32;
    select(editor, end - 1, end - 1);
    assert!(app.keyboard(editor, 9, KeyModifiers::default()));
    assert_eq!(selection(editor).end, end);
    assert!(editor_text(editor).ends_with("\t{\n\t\t\n\t}"));

    let start = 0;
    select(editor, start, editor_size(editor) as i32);
    assert!(app.indent_key(editor, false, true));
    assert_eq!(editor_text(editor), "root\nvalue\n{\n\t\n}");

    let source = "root\n\tvalue\n    aligned\n\t\tindented\n        twice";
    app.add_document(None, "Tab width".into(), source, Encoding::default())?;
    let editor = app.editor().unwrap();
    let x = |word: &str| {
        let mut point = Point::default();
        let position = text::wide_offset(source, source.find(word).unwrap());
        send(
            editor,
            EM_POSFROMCHAR,
            &mut point as *mut _ as usize,
            position as isize,
        );
        point.x
    };
    assert!(
        (x("value") - x("aligned")).abs() <= 2,
        "tab x {}, spaces x {}",
        x("value"),
        x("aligned")
    );
    assert!((x("indented") - x("twice")).abs() <= 2);
    unsafe { DestroyWindow(window) };
    Ok(())
}
