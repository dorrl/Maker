use super::*;

pub(super) extern "system" fn panel_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
) -> isize {
    match message {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            buffered_paint(window, |dc, area| {
                if let Some(paint) = PAINT.get() {
                    with_app(|app| {
                        if let Some(index) = app.video_index(window) {
                            app.documents[index]
                                .video
                                .as_ref()
                                .unwrap()
                                .paint_panel(dc, area, paint);
                        } else {
                            fill(dc, area, paint.chrome);
                        }
                    });
                }
            });
            return 0;
        }
        WM_DRAWITEM if lp != 0 => {
            let item = unsafe { &*(lp as *const DrawItem) };
            if let Some(action) = ACTIONS.get((item.id as usize).wrapping_sub(FIRST_BUTTON))
                && let Some(paint) = PAINT.get()
            {
                paint_button(item, paint, *action);
                return 1;
            }
        }
        WM_HSCROLL if lp != 0 && unsafe { GetDlgCtrlID(lp) } as usize == VOLUME_SLIDER => {
            with_app(|app| {
                if let Some(index) = app.video_index(lp) {
                    let view = app.documents[index].video.as_mut().unwrap();
                    let level = media_volume::RANGE.position(lp) as u32;
                    if view.playback.volume.output() != level {
                        view.playback.volume.set(level);
                        view.refresh_volume();
                        app.queue_session_save();
                    }
                }
            });
            return 0;
        }
        WM_COMMAND => {
            if wp & 0xffff == VOLUME_SLIDER && wp >> 16 == EN_SETFOCUS as usize {
                with_app(|app| app.focus_video(lp));
                return 0;
            }
            let index = (wp & 0xffff).wrapping_sub(FIRST_BUTTON);
            if let Some(&action) = ACTIONS.get(index) {
                match wp >> 16 {
                    0 if matches!(action, Action::Speed) => speed_menu(lp),
                    0 => {
                        with_app(|app| app.video_action(lp, action));
                    }
                    6 => {
                        with_app(|app| app.focus_video(lp));
                    }
                    _ => {}
                }
                return 0;
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wp, lp) }
}

fn paint_button(item: &DrawItem, paint: Paint, action: Action) {
    if matches!(action, Action::Mute) {
        media_volume::paint_button(item, paint, paint.chrome);
        return;
    }
    fill(item.dc, item.rect, paint.chrome);
    let tint = chrome::button_tint(item, paint, paint.control_rgb, false);
    fill_rounded(item.dc, item.rect, (paint.dpi / 24).max(2), tint);
    let color = if item.state & 4 != 0 {
        paint.muted
    } else {
        paint.foreground
    };
    let label = caption(item.window);
    let icon = match action {
        Action::Play => Some(if label == i18n::text("video.pause") {
            Icon::Pause
        } else if label == i18n::text("video.retry") {
            Icon::Redo
        } else {
            Icon::Play
        }),
        Action::Fullscreen => Some(if label == i18n::text("video.exit_fullscreen") {
            Icon::ExitFullscreen
        } else {
            Icon::Fullscreen
        }),
        Action::Edit if item.rect.width() < paint.dpi * 72 / 96 => Some(Icon::Edit),
        _ => None,
    };
    if let Some(icon) = icon {
        let side = (paint.dpi / 5)
            .min(item.rect.width())
            .min(item.rect.height());
        let area = Rect::from_size(
            item.rect.left + (item.rect.width() - side) / 2,
            item.rect.top + (item.rect.height() - side) / 2,
            side,
            side,
        );
        icons::paint(item.dc, area, icon, color);
    } else {
        let text = match action {
            Action::Back => "−10",
            Action::Forward => "+10",
            _ => &label,
        };
        draw_label(item.dc, item.rect, text, paint.font, color, true);
    }
}

pub(super) extern "system" fn surface_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
) -> isize {
    match message {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            paint_client(window, |dc, area| {
                with_app(|app| {
                    if let Some(index) = app.video_index(window)
                        && let Some(paint) = PAINT.get()
                    {
                        app.documents[index]
                            .video
                            .as_ref()
                            .unwrap()
                            .paint_surface(dc, area, paint);
                    } else {
                        fill_color(dc, area, BLACK);
                    }
                });
            });
            return 0;
        }
        WM_SETFOCUS => {
            with_app(|app| app.focus_video(window));
        }
        WM_LBUTTONDOWN => {
            unsafe { SetFocus(window) };
            with_app(|app| app.video_action(window, Action::Play));
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wp, lp) }
}

pub(super) extern "system" fn renderer_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
) -> isize {
    match message {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            paint_client(window, |dc, area| {
                let rendered = with_app(|app| {
                    app.video_index(unsafe { GetParent(window) })
                        .and_then(|index| app.documents[index].video.as_ref())
                        .and_then(|view| view.media.as_ref())
                        .is_some_and(|media| unsafe {
                            media.engine.UpdateVideoStream(None, None, None).is_ok()
                        })
                });
                if rendered != Some(true) {
                    fill_color(dc, area, BLACK);
                }
            });
            return 0;
        }
        WM_LBUTTONDOWN => return send(unsafe { GetParent(window) }, message, wp, lp),
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wp, lp) }
}

pub(super) extern "system" fn timeline_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
) -> isize {
    match message {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            buffered_paint(window, |dc, area| {
                with_app(|app| {
                    if let Some(index) = app.video_index(window)
                        && let Some(paint) = PAINT.get()
                    {
                        app.documents[index]
                            .video
                            .as_ref()
                            .unwrap()
                            .paint_timeline(dc, area, paint);
                    }
                });
            });
            return 0;
        }
        WM_SETFOCUS => {
            with_app(|app| app.focus_video(window));
            repaint(window);
        }
        WM_KILLFOCUS => repaint(window),
        WM_LBUTTONDOWN => {
            unsafe {
                SetFocus(window);
                SetCapture(window);
            }
            with_app(|app| {
                if let Some(index) = app.video_index(window) {
                    let view = app.documents[index].video.as_mut().unwrap();
                    view.drag = Some(view.drag_position(Point::packed(lp).x));
                    view.refresh_progress();
                }
            });
            return 0;
        }
        WM_MOUSEMOVE | WM_LBUTTONUP | WM_CAPTURECHANGED => {
            with_app(|app| {
                if let Some(index) = app.video_index(window) {
                    let view = app.documents[index].video.as_mut().unwrap();
                    if view.drag.is_none() {
                        return;
                    }
                    let position = view.drag_position(Point::packed(lp).x);
                    view.drag = (message == WM_MOUSEMOVE).then_some(position);
                    view.refresh_progress();
                    if message == WM_LBUTTONUP {
                        let result = view.seek(position);
                        app.video_result(result);
                        app.queue_session_save();
                    }
                }
            });
            if message == WM_LBUTTONUP {
                unsafe { ReleaseCapture() };
            }
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wp, lp) }
}

pub(super) extern "system" fn fullscreen_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
) -> isize {
    if message == WM_CLOSE {
        with_app(|app| app.video_action(window, Action::Fullscreen));
        return 0;
    }
    if message == WM_SIZE && wp != 1 {
        with_app(|app| {
            if let Some(index) = app.video_index(window) {
                app.documents[index]
                    .video
                    .as_mut()
                    .unwrap()
                    .layout(None, app.dpi);
            }
        });
    }
    unsafe { DefWindowProcW(window, message, wp, lp) }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn CreatePopupMenu() -> Handle;
    fn DestroyMenu(menu: Handle) -> i32;
    fn AppendMenuW(menu: Handle, flags: u32, id: usize, label: *const u16) -> i32;
    fn TrackPopupMenu(
        menu: Handle,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        window: Handle,
        rect: *const Rect,
    ) -> u32;
}

fn speed_menu(button: Handle) {
    let Some(rate) = with_app(|app| {
        app.video_index(button)
            .and_then(|index| app.documents[index].video.as_ref())
            .filter(|view| view.ready)
            .map(|view| view.playback.rate)
    })
    .flatten() else {
        return;
    };
    let menu = unsafe { CreatePopupMenu() };
    if menu == 0 {
        return;
    }
    let anchor = relative_rect(button, 0);
    let selected = unsafe {
        for (index, &rate_option) in RATES.iter().enumerate() {
            let label = format!("{rate_option}×")
                .encode_utf16()
                .chain([0])
                .collect::<Vec<_>>();
            AppendMenuW(
                menu,
                if rate == rate_option { 8 } else { 0 },
                index + 1,
                label.as_ptr(),
            );
        }
        // Return the selected command, with the bottom of the menu above its button.
        let selected = TrackPopupMenu(
            menu,
            0x01a0,
            anchor.left,
            anchor.top,
            0,
            GetParent(button),
            std::ptr::null(),
        );
        DestroyMenu(menu);
        selected
    };
    if let Some(&rate) = RATES.get((selected as usize).wrapping_sub(1)) {
        with_app(|app| {
            if let Some(index) = app.video_index(button) {
                let result = app.documents[index].video.as_mut().unwrap().set_rate(rate);
                app.video_result(result);
                app.queue_session_save();
            }
        });
    }
}
