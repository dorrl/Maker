use super::*;
use resvg::tiny_skia;
use std::collections::HashMap;
use tiny_skia::{Paint as Ink, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum Icon {
    Edit,
    Done,
    Select,
    Pan,
    Brush,
    Dots,
    Line,
    Curve,
    Rectangle,
    Ellipse,
    Fill,
    Eraser,
    Pick,
    Insert,
    Text,
    Resize,
    BringForward,
    SendBackward,
    Minus,
    Plus,
    Outline,
    Solid,
    Undo,
    Redo,
    Chevron,
    PreviousPage,
    NextPage,
    Play,
    Video,
    Pause,
    Stop,
    Record,
    Cut,
    Copy,
    Paste,
    Pitch,
    Speed,
    AudioInsert,
    AddTrack,
    Volume,
    Muted,
    Fullscreen,
    ExitFullscreen,
    Component,
    Codex,
}

thread_local! {
    static BITMAPS: RefCell<HashMap<(Icon, i32, u32), AlphaBitmap>> = RefCell::new(HashMap::new());
}

pub(super) fn paint(dc: Handle, area: Rect, icon: Icon, color: u32) {
    let size = area.width().min(area.height());
    if size <= 0 {
        return;
    }
    BITMAPS.with_borrow_mut(|bitmaps| {
        let key = (icon, size, color);
        if !bitmaps.contains_key(&key) {
            if bitmaps.len() >= 128 {
                bitmaps.clear();
            }
            if let Some(bitmap) = render(icon, size, color) {
                bitmaps.insert(key, bitmap);
            }
        }
        if let Some(bitmap) = bitmaps.get(&key) {
            bitmap.draw(
                dc,
                Rect::from_size(
                    area.left + (area.width() - size) / 2,
                    area.top + (area.height() - size) / 2,
                    size,
                    size,
                ),
            );
        }
    });
}

fn render(icon: Icon, size: i32, color: u32) -> Option<AlphaBitmap> {
    let mut pixmap = Pixmap::new(size as u32, size as u32)?;
    let transform = Transform::from_scale(size as f32 / 24.0, size as f32 / 24.0);
    let mut ink = Ink::default();
    ink.set_color_rgba8(color as u8, (color >> 8) as u8, (color >> 16) as u8, 255);
    let stroke = Stroke {
        width: 1.8,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Stroke::default()
    };
    let mut path = PathBuilder::new();
    let mut filled = false;
    let mut lines = |points: &[(f32, f32)]| {
        let (x, y) = points[0];
        path.move_to(x, y);
        for &(x, y) in &points[1..] {
            path.line_to(x, y);
        }
    };
    match icon {
        Icon::Edit => {
            lines(&[
                (4., 20.),
                (6., 14.),
                (17., 3.),
                (21., 7.),
                (10., 18.),
                (4., 20.),
            ]);
            lines(&[(14.5, 5.5), (18.5, 9.5)]);
        }
        Icon::Done => lines(&[(4., 12.), (9., 17.), (20., 6.)]),
        Icon::Select => {
            for (a, b) in [(4., 8.), (10., 14.), (16., 20.)] {
                lines(&[(a, 4.), (b, 4.)]);
                lines(&[(a, 20.), (b, 20.)]);
            }
            for (a, b) in [(4., 8.), (10., 14.), (16., 20.)] {
                lines(&[(4., a), (4., b)]);
                lines(&[(20., a), (20., b)]);
            }
        }
        Icon::Pan => {
            lines(&[(3., 12.), (21., 12.)]);
            lines(&[(12., 3.), (12., 21.)]);
            lines(&[(6., 9.), (3., 12.), (6., 15.)]);
            lines(&[(18., 9.), (21., 12.), (18., 15.)]);
            lines(&[(9., 6.), (12., 3.), (15., 6.)]);
            lines(&[(9., 18.), (12., 21.), (15., 18.)]);
        }
        Icon::Brush => {
            lines(&[(8., 14.), (17., 4.), (20., 4.), (20., 7.), (11., 16.)]);
            path.move_to(11., 16.);
            path.cubic_to(11., 20., 7., 21., 3., 20.);
            path.cubic_to(5., 19., 4., 15., 8., 14.);
            path.close();
        }
        Icon::Dots => {
            filled = true;
            for x in [5., 12., 19.] {
                for y in [5., 12., 19.] {
                    path.push_circle(x, y, 1.5);
                }
            }
        }
        Icon::Line => lines(&[(5., 19.), (19., 5.)]),
        Icon::Text => {
            lines(&[(4., 8.), (4., 4.), (20., 4.), (20., 8.)]);
            lines(&[(12., 4.), (12., 20.)]);
            lines(&[(8., 20.), (16., 20.)]);
        }
        Icon::Curve => {
            path.move_to(4., 18.);
            path.cubic_to(10., 18., 9., 6., 15., 6.);
            path.cubic_to(18., 6., 18., 10., 21., 10.);
            path.push_circle(4., 18., 1.2);
            path.push_circle(15., 6., 1.2);
            path.push_circle(21., 10., 1.2);
        }
        Icon::Resize => {
            lines(&[(4., 4.), (4., 20.), (20., 20.), (20., 4.), (4., 4.)]);
            lines(&[(8., 16.), (16., 8.)]);
            lines(&[(12., 8.), (16., 8.), (16., 12.)]);
            lines(&[(8., 12.), (8., 16.), (12., 16.)]);
        }
        Icon::BringForward | Icon::SendBackward => {
            lines(&[(3., 5.), (14., 5.), (14., 16.), (3., 16.), (3., 5.)]);
            lines(&[(7., 16.), (7., 20.), (18., 20.), (18., 13.)]);
            lines(&[(14., 9.), (18., 9.)]);
            if icon == Icon::BringForward {
                lines(&[(19., 12.), (19., 3.)]);
                lines(&[(16., 6.), (19., 3.), (22., 6.)]);
            } else {
                lines(&[(19., 3.), (19., 12.)]);
                lines(&[(16., 9.), (19., 12.), (22., 9.)]);
            }
        }
        Icon::Rectangle | Icon::Outline | Icon::Solid => {
            filled = matches!(icon, Icon::Solid);
            if let Some(rect) = tiny_skia::Rect::from_xywh(4., 6., 16., 12.) {
                path.push_rect(rect);
            }
        }
        Icon::Ellipse => {
            if let Some(rect) = tiny_skia::Rect::from_xywh(4., 6., 16., 12.) {
                path.push_oval(rect);
            }
        }
        Icon::Fill => {
            lines(&[(4., 12.), (10., 5.), (17., 12.), (10., 19.), (4., 12.)]);
            lines(&[(6., 12.), (16., 12.)]);
            lines(&[(8., 3.), (12., 7.)]);
            path.move_to(20., 12.);
            path.cubic_to(16., 17., 17., 20., 20., 20.);
            path.cubic_to(23., 20., 24., 17., 20., 12.);
            path.close();
        }
        Icon::Eraser => {
            lines(&[
                (3., 15.),
                (12., 5.),
                (19., 11.),
                (11., 20.),
                (8., 20.),
                (3., 15.),
            ]);
            lines(&[(7., 11.), (14., 17.)]);
            lines(&[(11., 20.), (21., 20.)]);
        }
        Icon::Pick => {
            lines(&[
                (5., 19.),
                (6., 15.),
                (15., 6.),
                (18., 9.),
                (9., 18.),
                (5., 19.),
            ]);
            lines(&[(13., 5.), (19., 11.)]);
            lines(&[(15., 6.), (18., 3.), (21., 6.), (18., 9.)]);
        }
        Icon::Insert => {
            lines(&[(20., 14.), (20., 20.), (4., 20.), (4., 5.), (12., 5.)]);
            lines(&[(4., 17.), (9., 11.), (16., 20.)]);
            lines(&[(17., 4.), (17., 12.)]);
            lines(&[(13., 8.), (21., 8.)]);
        }
        Icon::Minus => lines(&[(6., 12.), (18., 12.)]),
        Icon::Plus => {
            lines(&[(6., 12.), (18., 12.)]);
            lines(&[(12., 6.), (12., 18.)]);
        }
        Icon::Undo | Icon::Redo => {
            let x = |v| {
                if matches!(icon, Icon::Redo) {
                    24. - v
                } else {
                    v
                }
            };
            lines(&[(x(9.), 5.), (x(4.), 10.), (x(9.), 15.)]);
            path.move_to(x(4.), 10.);
            path.line_to(x(14.), 10.);
            path.cubic_to(x(21.), 10., x(22.), 19., x(15.), 19.);
        }
        Icon::Chevron => lines(&[(4., 9.), (12., 17.), (20., 9.)]),
        Icon::PreviousPage => lines(&[(15., 4.), (7., 12.), (15., 20.)]),
        Icon::NextPage => lines(&[(9., 4.), (17., 12.), (9., 20.)]),
        Icon::Play => {
            filled = true;
            lines(&[(7., 4.), (20., 12.), (7., 20.)]);
            path.close();
        }
        Icon::Video => {
            lines(&[(3., 5.), (21., 5.), (21., 19.), (3., 19.), (3., 5.)]);
            lines(&[(9.5, 8.5), (15.5, 12.), (9.5, 15.5), (9.5, 8.5)]);
        }
        Icon::Stop => {
            filled = true;
            path.push_rect(tiny_skia::Rect::from_xywh(5., 5., 14., 14.)?);
        }
        Icon::Pause => {
            filled = true;
            for x in [6., 14.] {
                path.push_rect(tiny_skia::Rect::from_xywh(x, 5., 4., 14.)?);
            }
        }
        Icon::Record => {
            filled = true;
            path.push_circle(12., 12., 7.5);
        }
        Icon::Cut => {
            lines(&[(9., 9.), (20., 20.)]);
            lines(&[(9., 15.), (20., 4.)]);
            path.push_circle(6.5, 6.5, 3.5);
            path.push_circle(6.5, 17.5, 3.5);
        }
        Icon::Copy => {
            lines(&[(14., 4.), (4., 4.), (4., 16.)]);
            path.push_rect(tiny_skia::Rect::from_xywh(8., 8., 12., 12.)?);
        }
        Icon::Paste => {
            lines(&[
                (9., 5.),
                (5., 5.),
                (5., 21.),
                (19., 21.),
                (19., 5.),
                (15., 5.),
            ]);
            path.push_rect(tiny_skia::Rect::from_xywh(9., 3., 6., 4.)?);
            path.move_to(9., 12.);
            path.line_to(15., 12.);
            path.move_to(9., 16.);
            path.line_to(15., 16.);
        }
        Icon::Pitch => {
            lines(&[(11., 17.), (11., 4.), (18., 7.)]);
            path.push_oval(tiny_skia::Rect::from_xywh(4., 14., 7., 6.)?);
        }
        Icon::Speed => {
            lines(&[(12., 14.), (17., 9.)]);
            path.move_to(5., 19.);
            path.cubic_to(-1., 12., 4., 4., 12., 4.);
            path.cubic_to(20., 4., 25., 12., 19., 19.);
            path.line_to(5., 19.);
        }
        Icon::AudioInsert => {
            lines(&[(3., 11.), (6., 11.), (8., 6.), (11., 17.), (13., 11.)]);
            lines(&[(18., 8.), (18., 16.)]);
            lines(&[(14., 12.), (22., 12.)]);
        }
        Icon::AddTrack => {
            lines(&[(3., 6.), (20., 6.)]);
            lines(&[(3., 12.), (10., 12.)]);
            lines(&[(3., 18.), (10., 18.)]);
            lines(&[(17., 11.), (17., 20.)]);
            lines(&[(13., 15.5), (21., 15.5)]);
        }
        Icon::Volume | Icon::Muted => {
            lines(&[
                (3., 9.),
                (7., 9.),
                (12., 5.),
                (12., 19.),
                (7., 15.),
                (3., 15.),
                (3., 9.),
            ]);
            if icon == Icon::Muted {
                lines(&[(16., 9.), (22., 15.)]);
                lines(&[(22., 9.), (16., 15.)]);
            } else {
                path.move_to(15., 8.);
                path.quad_to(19., 12., 15., 16.);
                path.move_to(18., 5.);
                path.quad_to(25., 12., 18., 19.);
            }
        }
        Icon::Fullscreen | Icon::ExitFullscreen => {
            let (outer, inner) = if icon == Icon::Fullscreen {
                (4., 9.)
            } else {
                (9., 4.)
            };
            for (flip_x, flip_y) in [(false, false), (true, false), (false, true), (true, true)] {
                let x = |v| if flip_x { 24. - v } else { v };
                let y = |v| if flip_y { 24. - v } else { v };
                lines(&[
                    (x(inner), y(outer)),
                    (x(outer), y(outer)),
                    (x(outer), y(inner)),
                ]);
            }
        }
        Icon::Codex => {
            lines(&[
                (5., 4.),
                (19., 4.),
                (22., 8.),
                (22., 16.),
                (19., 20.),
                (5., 20.),
                (2., 16.),
                (2., 8.),
                (5., 4.),
            ]);
            lines(&[(7., 9.), (11., 12.), (7., 15.)]);
            lines(&[(13., 15.), (17., 15.)]);
        }
        Icon::Component => {
            lines(&[(7., 6.), (2., 12.), (7., 18.)]);
            lines(&[(17., 6.), (22., 12.), (17., 18.)]);
            lines(&[(13.5, 5.), (10.5, 19.)]);
        }
    }
    if let Some(path) = path.finish() {
        if filled {
            pixmap.fill_path(&path, &ink, tiny_skia::FillRule::Winding, transform, None);
        } else {
            pixmap.stroke_path(&path, &ink, &stroke, transform, None);
        }
    }
    let mut pixels = pixmap.take();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    AlphaBitmap::new(size, size, &pixels).ok()
}
