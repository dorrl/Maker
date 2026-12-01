use super::*;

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
    pub(super) fn expand_html(&mut self, editor: Handle) -> bool {
        let Some(doc) = self
            .active
            .map(|index| &self.documents[index])
            .filter(|doc| {
                doc.editor == editor && doc.source_visible() && doc.language == Language::Html
            })
        else {
            return false;
        };
        if doc.is_preview() || editor_read_only(editor) {
            return false;
        }
        let caret = selection(editor);
        if caret.start != caret.end {
            return false;
        }
        let Some((_, start)) = editor_paragraph(editor, caret.start) else {
            return false;
        };
        if caret.start - start > 4096 {
            return false;
        }
        if editor_range(editor, caret.start, caret.start + 1).starts_with(|ch: char| {
            ch.is_alphanumeric() || matches!(ch, '_' | '-' | '#' | '.' | '*')
        }) {
            return false;
        }
        let line = editor_range(editor, start, caret.start);
        let unit = if self.settings.spaces == 0 {
            "\t"
        } else {
            &"        "[..self.settings.spaces]
        };
        let Some(expansion) = text::emmet::expand(&line, unit) else {
            return false;
        };
        let from = start + text::wide_offset(&line, expansion.start);
        let caret_after = from + text::wide_offset(&expansion.html, expansion.caret);
        self.dismiss_completion();
        select(editor, from, caret.start);
        self.insert(editor, &expansion.html);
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
    assert!(app.keyboard(editor, 9));
    let expanded = editor_text(editor);
    assert_eq!(expanded.matches("<a href=\"\">").count(), 3);
    let caret = selection(editor);
    assert_eq!(caret.start, caret.end);
    assert_eq!(editor_range(editor, caret.end, caret.end + 4), "</a>");
    send(editor, EM_UNDO, 0, 0);
    assert_eq!(editor_text(editor), short);

    app.new_document()?;
    let editor = app.editor().unwrap();
    assert!(app.pair_character(editor, '('));
    assert_eq!(editor_text(editor), "()");
    assert_eq!(selection(editor).start, 1);
    assert!(app.pair_character(editor, '['));
    assert!(app.keyboard(editor, 8));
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
    assert!(app.keyboard(editor, 0x2e));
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
