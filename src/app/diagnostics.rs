use super::*;

pub(super) const READY: u32 = 0x8056;
const MAX_SYNTAX_UNITS: usize = 1024 * 1024;

fn byte_position(source: &str, line: usize, column: usize, bytes: bool) -> usize {
    let start = if line > 1 {
        source
            .match_indices('\n')
            .nth(line - 2)
            .map_or(source.len(), |(at, _)| at + 1)
    } else {
        0
    };
    let tail = &source[start..];
    let line = tail.split('\n').next().unwrap_or_default();
    let mut column = if bytes {
        column.min(line.len())
    } else {
        line.char_indices()
            .nth(column)
            .map_or(line.len(), |(at, _)| at)
    };
    while !line.is_char_boundary(column) {
        column -= 1;
    }
    start + column
}

fn inspect(source: &str, language: Language, path: Option<&Path>) -> Vec<Selection> {
    if source.trim().is_empty() {
        return Vec::new();
    }
    let extension = |name| {
        path.and_then(Path::extension)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(name))
    };
    if language == Language::Json && extension("jsonc") {
        return Vec::new();
    }
    let mut bytes: Vec<_> =
        text::brackets_with_jsx(source, language, extension("jsx") || extension("tsx"))
            .into_iter()
            .map(|(at, _)| at)
            .collect();
    if bytes.is_empty() {
        let parse_error = match language {
            Language::Rust => syn::parse_file(source).err().map(|error| {
                let pos = error.span().start();
                byte_position(source, pos.line, pos.column, false)
            }),
            Language::Json => serde_json::from_str::<&serde_json::value::RawValue>(source)
                .err()
                .map(|error| {
                    byte_position(source, error.line(), error.column().saturating_sub(1), true)
                }),
            Language::Xml => roxmltree::Document::parse_with_options(
                source,
                roxmltree::ParsingOptions {
                    allow_dtd: true,
                    ..Default::default()
                },
            )
            .err()
            .map(|error| {
                let pos = error.pos();
                byte_position(
                    source,
                    pos.row as usize,
                    pos.col.saturating_sub(1) as usize,
                    false,
                )
            }),
            _ => None,
        };
        bytes.extend(parse_error);
    }
    bytes.sort_unstable();
    bytes.dedup();
    bytes
        .into_iter()
        .map(|at| {
            let start = if at == source.len() {
                source
                    .trim_end()
                    .char_indices()
                    .next_back()
                    .map_or(0, |(index, _)| index)
            } else {
                at
            };
            let position = text::wide_offset(source, start);
            let len = source[start..].chars().next().map_or(1, |c| c.len_utf16()) as i32;
            Selection {
                start: position,
                end: position + len,
            }
        })
        .collect()
}

impl App {
    pub(super) fn refresh_syntax_errors(&mut self, index: usize, full: bool) {
        let doc = &mut self.documents[index];
        if doc.cached_text.is_some()
            || !full
                && (doc.syntax_check.is_some()
                    || doc
                        .syntax_errors
                        .as_ref()
                        .is_some_and(|(revision, _)| *revision == doc.revision))
        {
            return;
        }
        let editor = doc.editor;
        let size = editor_size(editor);
        doc.syntax_check = None;
        let marks = if doc.is_preview()
            || matches!(
                doc.language,
                Language::Plain | Language::Diff | Language::Markdown | Language::Html
            )
            || size > MAX_SYNTAX_UNITS
        {
            Vec::new()
        } else {
            let source = editor_text(editor);
            let language = doc.language;
            if size > HIGHLIGHT_LIMIT {
                let (send, receive) = mpsc::channel();
                let path = doc.path.clone();
                let window = self.window;
                if thread::Builder::new()
                    .name("maker-syntax-check".into())
                    .spawn(move || {
                        let marks = inspect(&source, language, path.as_deref());
                        if send.send(marks).is_ok() {
                            unsafe { PostMessageW(window, READY, editor as usize, 0) };
                        }
                    })
                    .is_ok()
                {
                    doc.syntax_check = Some((doc.revision, receive));
                    return;
                }
                Vec::new()
            } else {
                inspect(&source, language, doc.path.as_deref())
            }
        };
        self.update_syntax_errors(index, marks);
    }

    pub(super) fn complete_syntax_check(&mut self, editor: Handle) {
        let Some(index) = self.documents.iter().position(|doc| doc.editor == editor) else {
            return;
        };
        let doc = &mut self.documents[index];
        let Some((revision, receive)) = &doc.syntax_check else {
            return;
        };
        let Ok(marks) = receive.try_recv() else {
            return;
        };
        let current = *revision == doc.revision;
        doc.syntax_check = None;
        if current {
            self.update_syntax_errors(index, marks);
        } else {
            self.refresh_syntax_errors(index, false);
        }
    }

    fn update_syntax_errors(&mut self, index: usize, marks: Vec<Selection>) {
        let doc = &mut self.documents[index];
        let editor = doc.editor;
        let repaint_needed = !marks.is_empty()
            || doc
                .syntax_errors
                .as_ref()
                .is_some_and(|(_, old)| !old.is_empty());
        doc.syntax_errors = Some((doc.revision, marks));
        if repaint_needed {
            repaint(editor);
            self.repaint_error_track(editor);
        }
    }

    fn errors(&self, editor: Handle) -> &[Selection] {
        self.documents
            .iter()
            .find(|doc| doc.editor == editor && !doc.is_preview())
            .and_then(|doc| {
                doc.syntax_errors
                    .as_ref()
                    .filter(|(revision, _)| *revision == doc.revision)
            })
            .map_or(&[], |(_, marks)| marks)
    }

    pub(super) fn paint_syntax_errors(&self, editor: Handle, dc: Handle) {
        let Some(palette) = PAINT.get() else {
            return;
        };
        let errors = self.errors(editor);
        if errors.is_empty() {
            return;
        }
        let mut view = Rect::default();
        send(editor, EM_GETRECT, 0, &mut view as *mut _ as isize);
        let color = palette.highlight(Color::UnmatchedBracket);
        with_clip(dc, view, || {
            for mark in errors {
                let Some(start) = swatches::position(editor, mark.start) else {
                    continue;
                };
                let y = start.y + palette.gutter_height - self.px(2).max(1);
                if y < view.top || y >= view.bottom || start.x >= view.right {
                    continue;
                }
                let end = swatches::position(editor, mark.end)
                    .filter(|end| end.y == start.y)
                    .map_or(start.x + palette.gutter_cell_width, |end| end.x)
                    .max(start.x + 3);
                let step = self.px(2).max(1);
                let mut from = Point { x: start.x, y };
                let mut low = false;
                while from.x < end {
                    let to = Point {
                        x: (from.x + step).min(end),
                        y: if low { y } else { y - step },
                    };
                    stroke_line(dc, from, to, color);
                    from = to;
                    low = !low;
                }
            }
        });
    }

    pub(super) fn paint_syntax_track(
        &self,
        editor: Handle,
        dc: Handle,
        area: Rect,
        palette: Paint,
    ) {
        let errors = self.errors(editor);
        if errors.is_empty() || area.height() <= 2 {
            return;
        }
        let last = (send(editor, EM_GETLINECOUNT, 0, 0) - 1).max(1);
        let height = self.px(2).max(2);
        let color = palette.highlight(Color::UnmatchedBracket);
        for mark in errors {
            let line = send(editor, EM_EXLINEFROMCHAR, 0, mark.start as isize).max(0);
            let offset = (line.min(last) * (area.height() - height) as isize / last) as i32;
            fill_color(
                dc,
                Rect::from_size(
                    area.left,
                    area.top + offset,
                    area.width().min(self.px(5)),
                    height,
                ),
                color,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_error_underlines_and_track_marks_clear_after_editing() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerSyntaxDecorationTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        app.add_document(
            Some(PathBuf::from("syntax.js")),
            "syntax.js".into(),
            "1;\n(\n2;",
            Encoding::default(),
        )?;
        let index = app.active.unwrap();
        let editor = app.documents[index].editor;
        let mark = app.errors(editor)[0];
        let palette = PAINT.get().unwrap();
        let color = palette.highlight(Color::UnmatchedBracket);
        let start = swatches::position(editor, mark.start).unwrap();
        let point = Point {
            x: start.x,
            y: start.y + palette.gutter_height - app.px(2).max(1),
        };
        assert_eq!(
            rendered_pixel(point, |dc| app.paint_syntax_errors(editor, dc))?,
            color
        );
        let rail = Rect::from_size(0, 0, 12, 102);
        let tick = Point {
            x: 0,
            y: (rail.height() - app.px(2).max(2)) / 2,
        };
        assert_eq!(
            rendered_pixel(tick, |dc| app.paint_syntax_track(editor, dc, rail, palette))?,
            color
        );
        select(editor, mark.start, mark.end);
        app.insert(editor, "()");
        app.format(index, false);
        assert!(app.errors(editor).is_empty());
        assert_ne!(
            rendered_pixel(tick, |dc| app.paint_syntax_track(editor, dc, rail, palette))?,
            color
        );
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn marks_unmatched_brackets_and_parser_errors_in_source_coordinates() {
        let rust = "fn main() { let café = ; }";
        let marks = inspect(rust, Language::Rust, Some(Path::new("test.rs")));
        let at = rust.find(';').unwrap();
        let start = text::wide_offset(rust, at);
        assert_eq!(
            marks,
            [Selection {
                start,
                end: start + 1
            }]
        );
        assert!(inspect("fn main() { let café = 1; }", Language::Rust, None).is_empty());

        let json = "{\"값😀\": }";
        let at = text::wide_offset(json, json.find('}').unwrap());
        assert_eq!(
            inspect(json, Language::Json, None),
            [Selection {
                start: at,
                end: at + 1
            }]
        );
        assert!(inspect("<html><item></html>", Language::Xml, None).len() == 1);

        let jsx = "const view = <Card>{ready && <Item />}</Card>; (";
        let at = text::wide_offset(jsx, jsx.len() - 1);
        assert_eq!(
            inspect(jsx, Language::TypeScript, Some(Path::new("test.tsx"))),
            [Selection {
                start: at,
                end: at + 1
            }]
        );
    }
}
