mod literal;

use super::{image_view::picker, *};
use image::Rgba;
use std::collections::HashMap;

pub(super) const OPEN: u32 = 0x8054;
const CONTEXT: i32 = 160;

thread_local! {
    static EDITORS: RefCell<HashMap<Handle, Preview>> = RefCell::new(HashMap::new());
    static PRESSED: Cell<Option<(Handle, u64, Selection)>> = const { Cell::new(None) };
}

#[derive(Default)]
struct Preview {
    revision: u64,
    viewport: Option<Viewport>,
    marks: Vec<Marker>,
    gaps: Vec<(GapKey, TextGap)>,
    continuations: Vec<(i32, TextGap)>,
    text_changed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Viewport {
    first: usize,
    scroll: (i32, i32),
    text: Rect,
}

#[derive(Clone)]
struct Marker {
    range: Selection,
    original: String,
    color: Rgba<u8>,
    square: Rect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GapKey {
    range: Selection,
    paragraph: bool,
}

pub(super) fn enable(editor: Handle) {
    EDITORS.with_borrow_mut(|editors| {
        editors.entry(editor).or_default();
    });
}

pub(super) fn invalidate(editor: Handle) {
    EDITORS.with(|editors| {
        let Ok(mut editors) = editors.try_borrow_mut() else {
            return;
        };
        let Some(preview) = editors.get_mut(&editor) else {
            return;
        };
        preview.revision = preview.revision.wrapping_add(1);
        preview.viewport = None;
        preview.text_changed = true;
        for mark in &preview.marks {
            repaint_rect(editor, mark.square);
        }
        // Some programmatic edits leave the native invalid region empty.
        repaint_rect(editor, Rect::from_size(0, 0, 1, 1));
    });
}

fn viewport(editor: Handle) -> Viewport {
    let mut scroll = Point::default();
    send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
    let mut text = Rect::default();
    send(editor, EM_GETRECT, 0, &mut text as *mut _ as isize);
    let client = bounds(editor);
    text.right = text.right.min(client.right);
    text.bottom = text.bottom.min(client.bottom);
    Viewport {
        first: send(editor, EM_GETFIRSTVISIBLELINE, 0, 0).max(0) as usize,
        scroll: (scroll.x, scroll.y),
        text,
    }
}

pub(super) fn scrolled(editor: Handle) {
    let previously_had_marks = EDITORS.with_borrow(|editors| {
        let preview = editors.get(&editor)?;
        (preview.viewport? != viewport(editor)).then_some(!preview.marks.is_empty())
    });
    match previously_had_marks {
        Some(true) => repaint(editor),
        Some(false) => repaint_rect(editor, Rect::from_size(0, 0, 1, 1)),
        None => {}
    }
}

pub(super) fn position(editor: Handle, index: i32) -> Option<Point> {
    let mut point = Point { x: 0, y: i32::MIN };
    send(
        editor,
        EM_POSFROMCHAR,
        &mut point as *mut _ as usize,
        index as isize,
    );
    (point.y != i32::MIN).then_some(point)
}

pub(super) fn prepare(editor: Handle) {
    with_preview(editor, |_, _, _| ());
}

fn visible_ranges(editor: Handle, view: Viewport) -> Vec<Selection> {
    let size = editor_size(editor) as i32;
    let rows = send(editor, EM_GETLINECOUNT, 0, 0).max(0) as usize;
    let mut ranges: Vec<Selection> = Vec::new();
    let line_start = |row| send(editor, EM_LINEINDEX, row, 0) as i32;
    for row in view.first..rows {
        let start = line_start(row);
        if start < 0 || start >= size {
            break;
        }
        let Some(top) = position(editor, start).map(|point| point.y) else {
            break;
        };
        if top >= view.text.bottom {
            break;
        }
        let end = if row + 1 < rows {
            line_start(row + 1).clamp(start, size)
        } else {
            size
        };
        let y = top.max(view.text.top);
        let from = editor_character_at(
            editor,
            Point {
                x: view.text.left,
                y,
            },
        )
        .clamp(start, end);
        let to = editor_character_at(
            editor,
            Point {
                x: view.text.right - 1,
                y,
            },
        )
        .clamp(from, end);
        let range = Selection {
            start: (from - CONTEXT).max(0),
            end: (to.min(from + 4096) + CONTEXT).min(size),
        };
        if let Some(last) = ranges.last_mut().filter(|last| range.start <= last.end) {
            last.end = last.end.max(range.end);
        } else {
            ranges.push(range);
        }
    }
    ranges
}

fn visible_literals(editor: Handle, view: Viewport) -> Vec<(GapKey, Marker)> {
    let mut literals = Vec::new();
    if view.text.width() == 0 || view.text.height() == 0 {
        return literals;
    }
    for range in visible_ranges(editor, view) {
        let source = editor_range(editor, range.start, range.end);
        for (offset, literal) in literal::scan(&source) {
            let start = range.start + offset;
            let paragraph = start == 0 || editor_line_break_before(editor, start);
            let gap = if paragraph {
                Selection {
                    start,
                    end: start + 1,
                }
            } else {
                // Spacing belongs to the source character before the literal.
                // Expand the range if it ends with a surrogate pair.
                let before = if start >= 2 {
                    editor_range(editor, start - 2, start)
                        .chars()
                        .next_back()
                        .map_or(1, |ch| ch.len_utf16() as i32)
                } else {
                    1
                };
                Selection {
                    start: start - before,
                    end: start,
                }
            };
            literals.push((
                GapKey {
                    range: gap,
                    paragraph,
                },
                Marker {
                    range: Selection {
                        start,
                        end: start + literal.text.encode_utf16().count() as i32,
                    },
                    original: literal.text.into(),
                    color: literal.color,
                    square: Rect::default(),
                },
            ));
        }
    }
    literals
}

fn swatch_size(paint: Paint) -> i32 {
    (15 * paint.dpi / 96).min(paint.gutter_height - 1).max(4)
}

fn update_gaps(editor: Handle, preview: &mut Preview, wanted: &[(GapKey, Marker)], paint: Paint) {
    if !preview.text_changed
        && preview
            .gaps
            .iter()
            .map(|(key, _)| key)
            .eq(wanted.iter().map(|(key, _)| key))
    {
        return;
    }
    preview.text_changed = false;
    if preview.gaps.is_empty() && wanted.is_empty() {
        return;
    }
    let Some(hold) = pause_formatting(editor) else {
        return;
    };
    let mask = send(editor, EM_SETEVENTMASK, 0, 0);
    let dirty = send(editor, EM_GETMODIFY, 0, 0);
    let read_only = editor_read_only(editor);
    if read_only {
        send(editor, EM_SETREADONLY, 0, 0);
    }
    let mut scroll = Point::default();
    send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
    for (_, gap) in preview.gaps.drain(..) {
        gap.set(0.0);
    }
    for (_, gap) in preview.continuations.drain(..) {
        gap.set(0.0);
    }
    let padding = (3 * paint.dpi / 96).max(2);
    let points = (swatch_size(paint) + 2 * padding) as f32 * 72.0 / paint.dpi as f32;
    for &(key, _) in wanted {
        if let Some(gap) = hold.text_gap(key.range.start, key.range.end, key.paragraph)
            && gap.set(points)
        {
            preview.gaps.push((key, gap));
        }
    }
    drop(hold);
    // A literal can move onto a continuation row while the preceding character
    // stays on the previous row. Reserve its room in that paragraph's wrap indent.
    let mut wrapped = Vec::new();
    for (key, mark) in wanted.iter().filter(|(key, _)| !key.paragraph) {
        if let (Some(text), Some(before)) = (
            position(editor, mark.range.start),
            position(editor, key.range.start),
        ) && text.y != before.y
            && let Some((_, start)) = editor_paragraph(editor, mark.range.start)
        {
            wrapped.push(start);
        }
    }
    wrapped.sort_unstable();
    wrapped.dedup();
    if !wrapped.is_empty()
        && let Some(hold) = pause_formatting(editor)
    {
        for start in wrapped {
            let first_has_swatch = wanted
                .iter()
                .any(|(key, _)| key.paragraph && key.range.start == start);
            if let Some(gap) = hold.text_gap(start, start + 1, true)
                && gap.set_indents(if first_has_swatch { 0.0 } else { -points }, points)
            {
                preview.continuations.push((start, gap));
            }
        }
    }
    if read_only {
        send(editor, EM_SETREADONLY, 1, 0);
    }
    send(editor, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
    send(editor, EM_SETMODIFY, usize::from(dirty != 0), 0);
    send(editor, EM_SETEVENTMASK, 0, mask);
    repaint(editor);
}

fn with_preview<T>(
    editor: Handle,
    use_preview: impl FnOnce(&Preview, Viewport, Paint) -> T,
) -> Option<T> {
    let paint = PAINT.get()?;
    EDITORS.with(|editors| {
        let mut editors = editors.try_borrow_mut().ok()?;
        let preview = editors.get_mut(&editor)?;
        let mut view = viewport(editor);
        if preview.viewport != Some(view) {
            let candidates = visible_literals(editor, view);
            update_gaps(editor, preview, &candidates, paint);
            view = viewport(editor);
            let size = swatch_size(paint);
            let padding = (3 * paint.dpi / 96).max(2);
            preview.marks = candidates
                .into_iter()
                .filter_map(|(key, mut mark)| {
                    if preview
                        .gaps
                        .binary_search_by_key(&key.range.start, |(key, _)| key.range.start)
                        .is_err()
                    {
                        return None;
                    }
                    let text = position(editor, mark.range.start)?;
                    let room = if key.paragraph {
                        view.text.left
                    } else {
                        let before = position(editor, key.range.start)?;
                        if before.y == text.y {
                            before.x
                        } else {
                            let (_, paragraph) = editor_paragraph(editor, mark.range.start)?;
                            preview
                                .continuations
                                .binary_search_by_key(&paragraph, |(start, _)| *start)
                                .ok()?;
                            view.text.left
                        }
                    };
                    let x = text.x - size - padding;
                    if x < room.max(view.text.left)
                        || x + size > view.text.right
                        || text.y >= view.text.bottom
                        || text.y + paint.gutter_height <= view.text.top
                    {
                        return None;
                    }
                    mark.square =
                        Rect::from_size(x, text.y + (paint.gutter_height - size) / 2, size, size);
                    Some(mark)
                })
                .collect();
            preview.viewport = Some(view);
        }
        Some(use_preview(preview, view, paint))
    })
}

pub(super) fn paint(editor: Handle, dc: Handle) {
    with_preview(editor, |preview, view, paint| {
        if preview.marks.is_empty() {
            return;
        }
        with_clip(dc, view.text, || {
            for mark in &preview.marks {
                picker::swatch(dc, mark.square, mark.color, paint);
            }
        });
    });
}

fn hit(editor: Handle, point: Point) -> Option<(u64, Marker)> {
    if editor_read_only(editor) {
        return None;
    }
    with_preview(editor, |preview, view, _| {
        if !view.text.has(point) {
            return None;
        }
        let mark = preview.marks.iter().find(|mark| mark.square.has(point))?;
        Some((preview.revision, mark.clone()))
    })
    .flatten()
}

pub(super) fn before_input(editor: Handle, message: u32, lp: isize) -> bool {
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let Some((revision, mark)) = hit(editor, Point::packed(lp)) else {
                return false;
            };
            unsafe { SetCapture(editor) };
            PRESSED.set(Some((editor, revision, mark.range)));
            true
        }
        WM_LBUTTONUP if PRESSED.get().is_some_and(|(owner, _, _)| owner == editor) => {
            let pressed = PRESSED.take();
            unsafe { ReleaseCapture() };
            if let Some((revision, mark)) = hit(editor, Point::packed(lp))
                && pressed == Some((editor, revision, mark.range))
            {
                unsafe { PostMessageW(GetParent(editor), OPEN, editor as usize, lp) };
            }
            true
        }
        WM_CAPTURECHANGED if PRESSED.get().is_some_and(|(owner, _, _)| owner == editor) => {
            PRESSED.set(None);
            false
        }
        WM_SETCURSOR if lp as u16 == 1 => {
            let hovered = cursor_position()
                .and_then(|point| hit(editor, map_point(0, editor, point)))
                .is_some();
            if hovered {
                cursor(32649); // IDC_HAND
            }
            hovered
        }
        WM_NCDESTROY => {
            let found = EDITORS.with_borrow_mut(|editors| editors.remove(&editor).is_some());
            if found {
                picker::close_for(editor);
            }
            false
        }
        _ => false,
    }
}

pub(super) fn open(owner: Handle, editor: Handle, point: Point) {
    if unsafe { IsWindowVisible(editor) } == 0 {
        return;
    }
    let Some((revision, mark)) = hit(editor, point) else {
        return;
    };
    with_app(App::dismiss_completion);
    unsafe { SetFocus(editor) };
    let dpi = PAINT.get().map_or(96, |paint| paint.dpi);
    if let Err(error) = picker::open_for_text(owner, editor, mark.color, dpi, move |color| {
        replace(editor, revision, &mark, color);
    }) {
        report_error(owner, &error.to_string());
    }
}

fn replace(editor: Handle, revision: u64, mark: &Marker, color: Rgba<u8>) {
    let current = EDITORS.with_borrow(|editors| {
        editors
            .get(&editor)
            .is_some_and(|preview| preview.revision == revision)
    });
    if !current
        || editor_read_only(editor)
        || color == mark.color
        || editor_range(editor, mark.range.start, mark.range.end) != mark.original
    {
        return;
    }
    let Some((0, original)) = literal::scan(&mark.original).next() else {
        return;
    };
    let updated = original.with_color(color);
    with_app(|app| app.invalidate_editor_styles(editor));
    send(editor, EM_STOPGROUPTYPING, 0, 0);
    select(editor, mark.range.start, mark.range.end);
    replace_selection(editor, &updated);
    send(editor, EM_STOPGROUPTYPING, 0, 0);
    with_app(|app| app.update_caret_status());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_swatches_open_picker_and_replace_only_the_chosen_literal() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerEditorSwatchesTest";
        setup(class, window_proc)?;
        let window = main_window(class)?;
        let palette = Paint::new(&Settings::default(), 96, window);
        PAINT.set(Some(palette));
        let editor = child(
            window,
            EDITOR,
            "RICHEDIT50W",
            "",
            ES_MULTILINE | ES_AUTOHSCROLL | WS_HSCROLL | WS_VSCROLL,
        )?;
        chrome::watch_control(editor, false);
        enable(editor);
        place(editor, 0, 0, 430, 160);
        send(editor, EM_SETTARGETDEVICE, 0, 1);
        send(editor, EM_SETEVENTMASK, 0, ENM_CHANGE);
        let source = format!(
            "한😀   #ABC, rgb( 4 5 6 / 50% )\n#ffeedd\n{}hsl(0 50% 75%)",
            "text\n".repeat(40)
        );
        set_editor_text(editor, &source);
        let settings = Settings::default();
        char_format(
            editor,
            4,
            palette.foreground,
            None,
            Some((&settings.font, settings.points)),
        );
        let line_start = text::wide_offset(&source, source.find("#ffeedd").unwrap());
        let first_x = position(editor, line_start).unwrap().x;
        show(window, true);
        show(editor, true);
        let marks = with_preview(editor, |preview, _, _| preview.marks.clone()).unwrap();
        assert_eq!(
            marks
                .iter()
                .map(|mark| mark.original.as_str())
                .collect::<Vec<_>>(),
            ["#ABC", "rgb( 4 5 6 / 50% )", "#ffeedd"]
        );
        let opaque = marks[0].square;
        assert!(opaque.width() >= 12, "expected a larger swatch");
        for mark in &marks {
            let literal = position(editor, mark.range.start).unwrap();
            assert!(
                mark.square.right < literal.x,
                "swatch must precede its text"
            );
        }
        assert!(position(editor, line_start).unwrap().x >= first_x + opaque.width());
        let pixel = Point {
            x: opaque.left + 2,
            y: opaque.top + 2,
        };
        let rendered = rendered_pixel(pixel, |dc| {
            send(editor, WM_PRINTCLIENT, dc as usize, 4); // PRF_CLIENT
        })?;
        assert_eq!(
            rendered,
            rgb(0xaa, 0xbb, 0xcc),
            "swatch width {}",
            opaque.width()
        );
        let square = marks[1].square;
        let point = Point {
            x: square.left + 1,
            y: square.top + 1,
        };
        let click = || {
            let packed = (point.x as u16 as u32 | (point.y as u16 as u32) << 16) as isize;
            send(editor, WM_LBUTTONDOWN, 1, packed);
            send(editor, WM_LBUTTONUP, 0, packed);
            let mut open: Msg = unsafe { zeroed() };
            assert_ne!(unsafe { PeekMessageW(&mut open, window, OPEN, OPEN, 1) }, 0);
            unsafe { DispatchMessageW(&open) };
            picker::input_for_test().expect("clicked swatch opens picker")
        };
        let input = click();
        title(input, "#01010101");
        assert_eq!(picker::key(input, 0x1b), Some(true));
        assert_eq!(editor_text(editor), source);
        let input = click();
        assert_eq!(caption(input), "#04050680");
        title(input, "#92566480");
        assert_eq!(picker::key(input, 13), Some(true));
        assert_eq!(
            editor_text(editor),
            source.replace("rgb( 4 5 6 / 50% )", "rgb(146 86 100 / 50%)")
        );
        assert_ne!(send(editor, EM_GETMODIFY, 0, 0), 0);
        send(editor, EM_UNDO, 0, 0);
        assert_eq!(editor_text(editor), source);

        send(editor, EM_SETREADONLY, 1, 0);
        assert!(hit(editor, point).is_none());
        let count = with_preview(editor, |preview, _, _| preview.marks.len());
        assert_eq!(count, Some(3));
        send(editor, EM_LINESCROLL, 0, 42);
        let last = with_preview(editor, |preview, _, _| {
            preview
                .marks
                .iter()
                .map(|mark| mark.original.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(last, Some(vec!["hsl(0 50% 75%)".into()]));

        send(editor, EM_SETREADONLY, 0, 0);
        send(editor, EM_LINESCROLL, 0, -42);
        prepare(editor);
        select(editor, line_start, line_start + 1);
        replace_selection(editor, "x");
        prepare(editor);
        assert_eq!(position(editor, line_start).unwrap().x, first_x);
        assert!(editor_text(editor).contains("xffeedd"));

        set_editor_text(editor, "some text before a long color #fff tail");
        send(editor, EM_SETTARGETDEVICE, 0, 0);
        place(editor, 0, 0, 260, 160);
        let mut found_wrap = false;
        for width in 130..260 {
            place(editor, 0, 0, width, 160);
            let placed = with_preview(editor, |preview, _, _| {
                (!preview.continuations.is_empty()).then_some(preview.marks.clone())
            })
            .flatten();
            if let Some(marks) = placed {
                assert_eq!(marks.len(), 1);
                let mark = &marks[0];
                assert!(mark.square.right < position(editor, mark.range.start).unwrap().x);
                found_wrap = true;
                break;
            }
        }
        assert!(found_wrap, "expected a color at the start of a wrapped row");

        unsafe { DestroyWindow(window) };
        PAINT.set(None);
        palette.release();
        Ok(())
    }
}
