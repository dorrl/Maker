use super::*;

pub(super) const READY: u32 = 0x8056;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Version {
    revision: u64,
    language: Language,
    jsx: bool,
}

impl Version {
    fn of(doc: &Document) -> Option<Self> {
        if doc.is_preview()
            || matches!(
                doc.language,
                Language::Plain | Language::Diff | Language::Markdown | Language::Html
            )
        {
            return None;
        }
        let extension = doc.path.as_deref().and_then(Path::extension);
        let is = |name| extension.is_some_and(|ext| ext.eq_ignore_ascii_case(name));
        if doc.language == Language::Json && is("jsonc") {
            return None;
        }
        Some(Self {
            revision: doc.revision,
            language: doc.language,
            jsx: is("jsx") || is("tsx"),
        })
    }
}

struct Mark {
    range: Selection,
    line: usize,
}

#[derive(Default)]
struct Report {
    marks: Vec<Mark>,
    last_line: usize,
}

#[derive(Default)]
pub(super) struct State {
    report: Option<(Version, Report)>,
    pending: Option<(Version, mpsc::Receiver<Report>)>,
}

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

fn inspect(source: &str, language: Language, jsx: bool) -> Report {
    if source.trim().is_empty() {
        return Report::default();
    }
    let mut bytes: Vec<_> = if language == Language::Xml {
        Vec::new()
    } else {
        text::brackets_with_jsx(source, language, jsx)
            .into_iter()
            .map(|(at, _)| at)
            .collect()
    };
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
    if bytes.is_empty() {
        return Report::default();
    }
    let (mut previous, mut position, mut line) = (0, 0, 0);
    let marks = bytes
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
            for ch in source[previous..start].chars() {
                position += ch.len_utf16() as i32;
                line += usize::from(ch == '\n');
            }
            previous = start;
            let len = source[start..].chars().next().map_or(1, |c| c.len_utf16()) as i32;
            Mark {
                range: Selection {
                    start: position,
                    end: position + len,
                },
                line,
            }
        })
        .collect();
    Report {
        marks,
        last_line: line + source[previous..].bytes().filter(|&ch| ch == b'\n').count(),
    }
}

impl App {
    pub(super) fn refresh_syntax_errors(&mut self, index: usize) {
        let doc = &mut self.documents[index];
        let editor = doc.editor;
        let Some(version) = Version::of(doc) else {
            if doc.diagnostics.report.take().is_some() {
                repaint(editor);
                self.repaint_error_track(editor);
            }
            return;
        };
        if doc.cached_text.is_some()
            || doc.diagnostics.pending.is_some()
            || doc
                .diagnostics
                .report
                .as_ref()
                .is_some_and(|(checked, _)| *checked == version)
        {
            return;
        }
        let size = editor_size(editor);
        let source = editor_text(editor);
        if size > HIGHLIGHT_LIMIT {
            let (send, receive) = mpsc::channel();
            let window = self.window;
            if thread::Builder::new()
                .name("maker-syntax-check".into())
                .spawn(move || {
                    let report = inspect(&source, version.language, version.jsx);
                    if send.send(report).is_ok() {
                        unsafe { PostMessageW(window, READY, editor as usize, 0) };
                    }
                })
                .is_ok()
            {
                doc.diagnostics.pending = Some((version, receive));
            }
            return;
        }
        let report = inspect(&source, version.language, version.jsx);
        self.update_syntax_errors(index, version, report);
    }

    pub(super) fn complete_syntax_check(&mut self, editor: Handle) {
        let Some(index) = self.documents.iter().position(|doc| doc.editor == editor) else {
            return;
        };
        let doc = &mut self.documents[index];
        let Some((version, receive)) = &doc.diagnostics.pending else {
            return;
        };
        let Ok(report) = receive.try_recv() else {
            return;
        };
        let version = *version;
        doc.diagnostics.pending = None;
        if Version::of(doc) == Some(version) {
            self.update_syntax_errors(index, version, report);
        } else {
            self.refresh_syntax_errors(index);
        }
    }

    fn update_syntax_errors(&mut self, index: usize, version: Version, report: Report) {
        let doc = &mut self.documents[index];
        let editor = doc.editor;
        let repaint_needed = !report.marks.is_empty()
            || doc
                .diagnostics
                .report
                .as_ref()
                .is_some_and(|(_, old)| !old.marks.is_empty());
        doc.diagnostics.report = Some((version, report));
        if repaint_needed {
            repaint(editor);
            self.repaint_error_track(editor);
        }
    }

    fn syntax_report(&self, editor: Handle) -> Option<&Report> {
        let doc = self.documents.iter().find(|doc| doc.editor == editor)?;
        let version = Version::of(doc)?;
        let (checked, report) = doc.diagnostics.report.as_ref()?;
        (*checked == version && doc.cached_text.is_none()).then_some(report)
    }

    pub(super) fn paint_syntax_errors(&self, editor: Handle, dc: Handle) {
        let Some(palette) = PAINT.get() else {
            return;
        };
        let Some(report) = self
            .syntax_report(editor)
            .filter(|report| !report.marks.is_empty())
        else {
            return;
        };
        let mut view = Rect::default();
        send(editor, EM_GETRECT, 0, &mut view as *mut _ as isize);
        if view.width() == 0 || view.height() == 0 {
            return;
        }
        let first_line = send(editor, EM_GETFIRSTVISIBLELINE, 0, 0).max(0) as usize;
        let first = send(editor, EM_LINEINDEX, first_line, 0).max(0) as i32;
        let last = editor_character_at(
            editor,
            Point {
                x: view.right - 1,
                y: view.bottom - 1,
            },
        )
        .max(first);
        let at = report.marks.partition_point(|mark| mark.range.end <= first);
        let color = palette.highlight(Color::UnmatchedBracket);
        with_clip(dc, view, || {
            for mark in &report.marks[at..] {
                if mark.range.start > last {
                    break;
                }
                let Some(start) = swatches::position(editor, mark.range.start) else {
                    continue;
                };
                let y = start.y + palette.gutter_height - self.px(2).max(1);
                if y < view.top || y >= view.bottom || start.x >= view.right {
                    continue;
                }
                let end = swatches::position(editor, mark.range.end)
                    .filter(|end| end.y == start.y)
                    .map_or(start.x + palette.gutter_cell_width, |end| end.x)
                    .max(start.x + 3)
                    .min(view.right);
                let step = self.px(2).max(1);
                let left = start.x.max(view.left);
                if left < end {
                    let segments = (end - left + step - 1) / step;
                    let points = (0..=segments).map(|i| Point {
                        x: (left + i * step).min(end),
                        y: y - (i % 2) * step,
                    });
                    stroke_polyline(dc, points, color);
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
        let Some(report) = self.syntax_report(editor) else {
            return;
        };
        let height = self.px(2).max(2);
        if area.height() <= height {
            return;
        }
        let color = palette.highlight(Color::UnmatchedBracket);
        let pixel = |mark: &Mark| {
            let offset =
                mark.line as u64 * (area.height() - height) as u64 / report.last_line.max(1) as u64;
            area.top + offset as i32
        };
        let mut marks = report.marks.as_slice();
        while let Some(mark) = marks.first() {
            let y = pixel(mark);
            fill_color(
                dc,
                Rect::from_size(area.left, y, area.width().min(self.px(5)), height),
                color,
            );
            marks = &marks[marks.partition_point(|mark| pixel(mark) == y)..];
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
        let mark = app.syntax_report(editor).unwrap().marks[0].range;
        let palette = PAINT.get().unwrap();
        let color = palette.highlight(Color::UnmatchedBracket);
        let start = swatches::position(editor, mark.start).unwrap();
        let point = Point {
            x: start.x,
            y: start.y + palette.gutter_height - app.px(2).max(1),
        };
        let underline = |app: &App| {
            rendered_pixel(point, |dc| {
                fill_color(dc, bounds(editor), palette.editor_rgb);
                app.paint_syntax_errors(editor, dc);
            })
        };
        let painted = underline(&app)?;
        assert_ne!(painted, palette.editor_rgb);
        for shift in [0, 8, 16] {
            let channel = |rgb: u32| (rgb >> shift) & 255;
            let background = channel(palette.editor_rgb);
            let foreground = channel(color);
            assert!(
                (background.min(foreground)..=background.max(foreground))
                    .contains(&channel(painted))
            );
        }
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
        assert!(app.syntax_report(editor).unwrap().marks.is_empty());
        assert_eq!(underline(&app)?, palette.editor_rgb);
        assert_ne!(
            rendered_pixel(tick, |dc| app.paint_syntax_track(editor, dc, rail, palette))?,
            color
        );
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn a_large_file_reports_errors_on_the_entire_scroll_track() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerFullFileDiagnosticsTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        let mut source = "function test() {\n".to_owned();
        source.push_str(&")\n".repeat(200));
        source.push_str(
            &"// Padding with bracket-looking text [}] to check the whole file.\n".repeat(17_000),
        );
        source.push_str("}\n]");
        assert!(source.len() > 1024 * 1024);
        app.add_document(
            Some(PathBuf::from("all-errors.js")),
            "all-errors.js".into(),
            &source,
            Encoding::default(),
        )?;
        let index = app.active.unwrap();
        let editor = app.documents[index].editor;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        while app.syntax_report(editor).is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "full file inspection timed out"
            );
            app.complete_syntax_check(editor);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let report = app.syntax_report(editor).unwrap();
        assert_eq!(report.marks.len(), 201);
        assert_eq!(report.marks.first().unwrap().line, 1);
        let mark = report.marks.last().unwrap();
        assert_eq!(mark.line, report.last_line);
        assert_eq!(mark.range.start as usize, source.len() - 1);
        assert_eq!(send(editor, EM_GETFIRSTVISIBLELINE, 0, 0), 0);

        let palette = PAINT.get().unwrap();
        let rail = Rect::from_size(0, 0, 12, 102);
        let tail = Point {
            x: 0,
            y: rail.bottom - 1,
        };
        assert_eq!(
            rendered_pixel(tail, |dc| app.paint_syntax_track(editor, dc, rail, palette))?,
            palette.highlight(Color::UnmatchedBracket)
        );
        let open = source.find('{').unwrap() as i32;
        select(editor, open, open + 1);
        assert_ne!(
            selection_foreground(editor),
            palette.highlight(Color::UnmatchedBracket)
        );
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn marks_unmatched_brackets_and_parser_errors_in_source_coordinates() {
        let ranges = |source, language, jsx| {
            inspect(source, language, jsx)
                .marks
                .into_iter()
                .map(|mark| mark.range)
                .collect::<Vec<_>>()
        };
        let rust = "fn main() { let café = ; }";
        let marks = ranges(rust, Language::Rust, false);
        let at = rust.find(';').unwrap();
        let start = text::wide_offset(rust, at);
        assert_eq!(
            marks,
            [Selection {
                start,
                end: start + 1
            }]
        );
        assert!(ranges("fn main() { let café = 1; }", Language::Rust, false).is_empty());

        let json = "{\"값😀\": }";
        let at = text::wide_offset(json, json.find('}').unwrap());
        assert_eq!(
            ranges(json, Language::Json, false),
            [Selection {
                start: at,
                end: at + 1
            }]
        );
        assert_eq!(ranges("<html><item></html>", Language::Xml, false).len(), 1);

        let jsx = "const view = <Card>{ready && <Item />}</Card>; (";
        let at = text::wide_offset(jsx, jsx.len() - 1);
        assert_eq!(
            ranges(jsx, Language::TypeScript, true),
            [Selection {
                start: at,
                end: at + 1
            }]
        );
    }
}
