// Shared geometry for the editor and the icon resources embedded by build.rs.
// Pixel marks use an 18x18 grid. Line icons use a 24x24 grid.
type Block = (i32, i32, i32, i32);

const TEETH: &[Block] = &[
    (5, 3, 8, 12),
    (3, 5, 12, 8),
    (8, 1, 2, 3),
    (8, 14, 2, 3),
    (1, 8, 3, 2),
    (14, 8, 3, 2),
    (3, 3, 3, 3),
    (12, 3, 3, 3),
    (3, 12, 3, 3),
    (12, 12, 3, 3),
];
const LANDSCAPE: &[Block] = &[
    (6, 5, 2, 2),
    (6, 12, 6, 1),
    (7, 11, 5, 1),
    (9, 10, 3, 1),
    (10, 9, 2, 1),
];

pub fn rust<T: Copy>(mut pixel: impl FnMut(i32, i32, i32, i32, T), ink: T, background: T) {
    for &(x, y, w, h) in TEETH {
        pixel(x, y, w, h, ink);
    }
    pixel(5, 5, 8, 8, background);
}

pub fn image<T: Copy>(mut pixel: impl FnMut(i32, i32, i32, i32, T), ink: T, background: T) {
    pixel(3, 2, 12, 14, ink);
    pixel(5, 4, 8, 10, background);
    for &(x, y, w, h) in LANDSCAPE {
        pixel(x, y, w, h, ink);
    }
}

pub const VIDEO: &[&[(f32, f32)]] = &[
    &[(3., 5.), (21., 5.), (21., 19.), (3., 19.), (3., 5.)],
    &[(9.5, 8.5), (15.5, 12.), (9.5, 15.5), (9.5, 8.5)],
];
pub const COMPONENT: &[&[(f32, f32)]] = &[
    &[(7., 6.), (2., 12.), (7., 18.)],
    &[(17., 6.), (22., 12.), (17., 18.)],
    &[(13.5, 5.), (10.5, 19.)],
];
pub const NOTE: &[(f32, f32)] = &[(11., 17.), (11., 4.), (18., 7.)];
pub const NOTE_HEAD: (f32, f32, f32, f32) = (4., 14., 7., 6.);

pub fn glyph(code: usize) -> (&'static str, usize) {
    match code {
        4 => ("JS", 2),
        5 => ("TS", 3),
        6 => ("Py", 3),
        7 => ("{}", 2),
        8 => ("<>", 1),
        9 => ("≡", 3),
        11 => (">_", 5),
        12 => ("# ", 4),
        13 => ("!", 1),
        _ => ("□", 0),
    }
}
