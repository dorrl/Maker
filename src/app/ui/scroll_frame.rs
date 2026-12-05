use super::*;
use crate::app::chrome::Thumb;

pub(in crate::app) const REPAINT: u32 = 0x8000;
const WM_STYLECHANGING: u32 = 0x007c;
const WM_NCLBUTTONUP: u32 = 0x00a2;
const WM_CANCELMODE: u32 = 0x001f;
const WM_CHAR: u32 = 0x0102;
const HTVSCROLL: usize = 7;

#[derive(Clone, Copy)]
struct Drag {
    window: Handle,
    grab: i32,
    captured: bool,
}

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
}

pub(in crate::app) fn attach(window: Handle, list: bool) {
    if window != 0 {
        subclass(window, proc, usize::from(list));
        hide_native_vertical_scroll(window, true);
    }
}

fn rail_width(window: Handle) -> i32 {
    14 * unsafe { GetDpiForWindow(window) }.max(96) as i32 / 96
}

fn geometry(window: Handle) -> (Rect, Rect, Rect) {
    let outer = relative_rect(window, 0);
    let origin = map_point(window, 0, Point::default());
    let size = bounds(window);
    let client = Rect::from_size(
        origin.x - outer.left,
        origin.y - outer.top,
        size.width(),
        size.height(),
    );
    let rail = Rect {
        left: client.right,
        right: (client.right + rail_width(window)).min(outer.width()),
        ..client
    };
    (outer, client, rail)
}

fn range(window: Handle, list: bool) -> ScrollInfo {
    let (count, position, height, viewport) = if list {
        (
            send(window, LB_GETCOUNT, 0, 0),
            send(window, LB_GETTOPINDEX, 0, 0),
            send(window, LB_GETITEMHEIGHT, 0, 0).max(1) as i32,
            bounds(window).height(),
        )
    } else {
        let font = send(window, WM_GETFONT, 0, 0);
        let mut rect = Rect::default();
        send(window, EM_GETRECT, 0, &mut rect as *mut _ as isize);
        (
            send(window, EM_GETLINECOUNT, 0, 0),
            send(window, EM_GETFIRSTVISIBLELINE, 0, 0),
            cell_size(window, font).y.max(1),
            rect.height(),
        )
    };
    ScrollInfo::for_range(
        0,
        count.max(1) as i32 - 1,
        (viewport / height).max(1) as u32,
        position.max(0) as i32,
    )
}

fn scroll(window: Handle, list: bool, info: ScrollInfo, position: i32) {
    let last = (info.max + 1 - info.page as i32).max(0);
    let position = position.clamp(0, last);
    if position == info.position {
        return;
    }
    if list {
        send(window, LB_SETTOPINDEX, position as usize, 0);
    } else {
        send(
            window,
            EM_LINESCROLL,
            0,
            (position - info.position) as isize,
        );
    }
}

fn thumb(window: Handle, info: ScrollInfo, rail: Rect) -> Option<Thumb> {
    Thumb::measure(info, rail.height(), rail_width(window) + 4)
}

fn stop_drag(window: Handle) {
    if let Some(drag) = DRAG.get().filter(|drag| drag.window == window) {
        DRAG.set(None);
        if drag.captured && unsafe { GetCapture() } == window {
            unsafe { ReleaseCapture() };
        }
    }
}

fn paint(window: Handle, list: bool, frame: bool) {
    let Some(palette) = PAINT.get() else {
        return;
    };
    if unsafe { IsWindowVisible(window) } == 0 {
        return;
    }
    let (outer, client, rail) = geometry(window);
    let thumb = thumb(window, range(window, list), rail);
    with_window_dc(window, |dc| {
        if frame {
            for band in [
                Rect::from_size(0, 0, outer.width(), client.top),
                Rect::from_size(
                    0,
                    client.bottom,
                    outer.width(),
                    outer.height() - client.bottom,
                ),
                Rect::from_size(0, client.top, client.left, client.height()),
                Rect::from_size(
                    rail.right,
                    client.top,
                    outer.width() - rail.right,
                    client.height(),
                ),
            ] {
                fill(dc, band, palette.border);
            }
        }
        buffered_draw(dc, rail, |dc| {
            fill(dc, rail, palette.menu);
            if let Some(thumb) = thumb {
                let inset = (rail.width() / 3).max(1);
                let rect = Rect::from_size(
                    rail.left + inset,
                    rail.top + thumb.start,
                    rail.width() - 2 * inset,
                    thumb.length,
                );
                fill_rounded(dc, rect, inset, palette.thumb_rgb);
            }
        });
    });
}

fn drag_input(window: Handle, list: bool, message: u32, screen: Point) -> bool {
    let (outer, _, rail) = geometry(window);
    let point = Point {
        x: screen.x - outer.left,
        y: screen.y - outer.top,
    };
    let held = DRAG.get().filter(|drag| drag.window == window);
    let y = point.y - rail.top;
    match message {
        WM_LBUTTONDOWN | WM_NCLBUTTONDOWN | WM_LBUTTONDBLCLK if rail.has(point) => {
            let info = range(window, list);
            if let Some(thumb) = thumb(window, info, rail) {
                let grab = if (thumb.start..thumb.start + thumb.length).contains(&y) {
                    y - thumb.start
                } else {
                    thumb.length / 2
                };
                let captured = unsafe { GetCapture() == 0 };
                if captured {
                    unsafe { SetCapture(window) };
                }
                DRAG.set(Some(Drag {
                    window,
                    grab,
                    captured,
                }));
                scroll(window, list, info, thumb.position(y - grab));
            }
            true
        }
        WM_MOUSEMOVE | WM_NCMOUSEMOVE if let Some(drag) = held => {
            let info = range(window, list);
            if let Some(thumb) = thumb(window, info, rail) {
                scroll(window, list, info, thumb.position(y - drag.grab));
            }
            true
        }
        WM_LBUTTONUP | WM_NCLBUTTONUP if held.is_some() => {
            stop_drag(window);
            true
        }
        _ => false,
    }
}

pub(in crate::app) fn combo_input(combo: Handle, message: u32, wp: usize, lp: isize) -> bool {
    let dragging = DRAG.get().is_some();
    if !matches!(message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MOUSEWHEEL)
        && !(dragging && matches!(message, WM_MOUSEMOVE | WM_LBUTTONUP | WM_CAPTURECHANGED))
    {
        return false;
    }
    let list = combo_info(combo).list;
    if message == WM_CAPTURECHANGED {
        stop_drag(list);
        return false;
    }
    if list == 0 || unsafe { IsWindowVisible(list) } == 0 {
        return false;
    }
    if message == WM_MOUSEWHEEL {
        if wp & 0x0c == 0 && relative_rect(list, 0).has(Point::packed(lp)) {
            send(list, message, wp, lp);
            return true;
        }
        return false;
    }
    drag_input(list, true, message, map_point(combo, 0, Point::packed(lp)))
}

extern "system" fn proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
    _: usize,
    kind: usize,
) -> isize {
    let list = kind != 0;
    match message {
        WM_STYLECHANGING if wp as i32 == -16 && lp != 0 => {
            // Combo list boxes can request WS_VSCROLL when their contents change.
            unsafe { *(lp as *mut u32).add(1) &= !WS_VSCROLL };
        }
        WM_NCCALCSIZE if lp != 0 => {
            unsafe { DefSubclassProc(window, message, wp, lp) };
            let rect = unsafe { &mut *(lp as *mut Rect) };
            rect.right = (rect.right - rail_width(window)).max(rect.left);
            return 0;
        }
        WM_NCHITTEST => {
            let (outer, _, rail) = geometry(window);
            let point = Point::packed(lp);
            if rail.has(Point {
                x: point.x - outer.left,
                y: point.y - outer.top,
            }) {
                return HTVSCROLL as isize;
            }
        }
        WM_NCPAINT | REPAINT => {
            hide_native_vertical_scroll(window, false);
            paint(window, list, true);
            return 0;
        }
        WM_MOUSEWHEEL if wp & 0x0c == 0 => {
            let (steps, page) = chrome::wheel_movement(window, wp);
            if steps != 0 {
                let info = range(window, list);
                let distance = if page {
                    steps.saturating_mul(info.page as i32)
                } else {
                    steps
                };
                scroll(window, list, info, info.position.saturating_sub(distance));
            }
            return 0;
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONUP | WM_NCMOUSEMOVE if wp == HTVSCROLL => {
            drag_input(window, list, message, Point::packed(lp));
            return 0;
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_MOUSEMOVE => {
            let is_drag = DRAG.get().is_some_and(|drag| drag.window == window);
            if (is_drag || matches!(message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK))
                && drag_input(
                    window,
                    list,
                    message,
                    map_point(window, 0, Point::packed(lp)),
                )
            {
                return 0;
            }
        }
        WM_CAPTURECHANGED | WM_CANCELMODE | WM_NCDESTROY => stop_drag(window),
        WM_SHOWWINDOW if wp == 0 => stop_drag(window),
        _ => {}
    }
    let result = unsafe { DefSubclassProc(window, message, wp, lp) };
    if matches!(
        message,
        WM_PAINT
            | WM_SHOWWINDOW
            | WM_KEYDOWN
            | WM_CHAR
            | WM_SETTEXT
            | WM_VSCROLL
            | LB_SETTOPINDEX
            | EM_LINESCROLL
    ) {
        hide_native_vertical_scroll(window, false);
        paint(window, list, false);
    }
    result
}

#[cfg(test)]
#[test]
fn popup_and_edit_scroll_without_a_native_scrollbar() -> io::Result<()> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowLongW(window: Handle, index: i32) -> i32;
    }
    let _ole = Ole::init()?;
    let class = "MakerScrollFrameTest";
    setup(class, window_proc)?;
    let parent = main_window(class)?;
    let text = (0..70)
        .map(|row| format!("Line {row}\r\n"))
        .collect::<String>();
    let edit = multiline_input(parent, &text)?;
    place(edit, 10, 10, 220, 135);
    show(edit, true);
    let combo = child(parent, 50, "COMBOBOX", "", WS_TABSTOP | WS_VSCROLL | 2)?;
    preferences::theme_list_choice(combo);
    place(combo, 10, 160, 220, 145);
    show(combo, true);
    for row in 0..40 {
        let label: Vec<u16> = format!("Font {row}").encode_utf16().chain([0]).collect();
        send(combo, CB_ADDSTRING, 0, label.as_ptr() as isize);
    }
    show(parent, true);

    let click_end = |window: Handle, list: bool| {
        let (outer, _, rail) = geometry(window);
        assert_eq!(
            unsafe { GetWindowLongW(window, -16) } as u32 & WS_VSCROLL,
            0,
            "native scrollbar before handling input, list={list}"
        );
        let before = range(window, list);
        assert!(thumb(window, before, rail).is_some());
        let x = outer.left + rail.left + 2;
        let y = outer.top + rail.bottom - 3;
        let point = (x as u16 as isize) | ((y as u16 as isize) << 16);
        assert_eq!(send(window, WM_NCHITTEST, 0, point), HTVSCROLL as isize);
        send(window, WM_NCLBUTTONDOWN, HTVSCROLL, point);
        send(window, WM_NCLBUTTONUP, HTVSCROLL, point);
        assert!(range(window, list).position > before.position);
        assert_eq!(
            unsafe { GetWindowLongW(window, -16) } as u32 & WS_VSCROLL,
            0,
            "native scrollbar after handling input, list={list}"
        );
    };
    click_end(edit, false);
    send(combo, 0x014f, 1, 0); // CB_SHOWDROPDOWN
    let list = combo_info(combo).list;
    assert_ne!(unsafe { IsWindowVisible(list) }, 0);
    if wheel_scroll_lines() != 0 {
        let (area, _, _) = geometry(list);
        let point = ((area.left + 5) as u16 as isize) | (((area.top + 5) as u16 as isize) << 16);
        send(
            combo,
            WM_MOUSEWHEEL,
            ((-120_i16) as u16 as usize) << 16,
            point,
        );
        assert!(range(list, true).position > 0);
        send(list, LB_SETTOPINDEX, 0, 0);
    }
    click_end(list, true);
    send(combo, 0x014f, 0, 0);
    unsafe { DestroyWindow(parent) };
    Ok(())
}
