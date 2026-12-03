use super::{
    edit::{Position, Region},
    *,
};
use image::RgbaImage;
use std::collections::HashMap;

const MAX_OBJECTS: usize = 128;
const GUIDE_COLOR: u32 = 0x00406bff;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Guide {
    Align {
        coordinate: f64,
        reference: Region,
    },
    Gap {
        first: Region,
        second: Region,
        moving_slot: usize,
    },
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct Guides {
    moving: Option<Region>,
    axes: [Option<Guide>; 2],
}

#[derive(Clone, Copy)]
struct Choice {
    delta: f64,
    guide: Guide,
    distance: f64,
}

pub(super) struct Scene<'a> {
    pub size: Position,
    pub radius: Position,
    pub objects: &'a [Region],
    pub integer: bool,
}

fn axis(point: Position, a: usize) -> f64 {
    if a == 0 { point.0 } else { point.1 }
}

fn span(region: Region, a: usize) -> (f64, f64) {
    (axis(region.low, a), axis(region.high, a))
}

fn center(range: (f64, f64)) -> f64 {
    (range.0 + range.1) * 0.5
}

pub(super) fn offset(region: Region, (x, y): Position) -> Region {
    Region {
        low: (region.low.0 + x, region.low.1 + y),
        high: (region.high.0 + x, region.high.1 + y),
    }
}

fn intersection(a: Region, b: Region) -> Option<Region> {
    let low = (a.low.0.max(b.low.0), a.low.1.max(b.low.1));
    let high = (a.high.0.min(b.high.0), a.high.1.min(b.high.1));
    (low.0 < high.0 && low.1 < high.1).then_some(Region { low, high })
}

pub(super) fn clip_to_canvas(region: Region, size: Position) -> Option<Region> {
    intersection(
        region,
        Region {
            low: (0.0, 0.0),
            high: size,
        },
    )
}

fn selected(object: Region, selection: Region, raster: bool) -> bool {
    if raster {
        return intersection(object, selection).is_some();
    }
    object.low.0 >= selection.low.0
        && object.low.1 >= selection.low.1
        && object.high.0 <= selection.high.0
        && object.high.1 <= selection.high.1
}

pub(super) fn selection_subject(objects: &[Region], selection: Region, raster: bool) -> Region {
    objects
        .iter()
        .copied()
        .filter(|&object| selected(object, selection, raster))
        .filter_map(|object| intersection(object, selection))
        .reduce(|a, b| Region {
            low: (a.low.0.min(b.low.0), a.low.1.min(b.low.1)),
            high: (a.high.0.max(b.high.0), a.high.1.max(b.high.1)),
        })
        .unwrap_or(selection)
}

impl Scene<'_> {
    fn canvas(&self) -> Region {
        Region {
            low: (0.0, 0.0),
            high: self.size,
        }
    }

    fn closest(
        &self,
        a: usize,
        moving: Region,
        allowed: (f64, f64),
        ignore: Option<Region>,
        point: bool,
    ) -> Option<Choice> {
        let radius = axis(self.radius, a);
        if radius <= 0.0 {
            return None;
        }
        let (low, high) = span(moving, a);
        let objects = || {
            self.objects.iter().copied().filter(|&object| {
                !ignore.is_some_and(|excluded| selected(object, excluded, self.integer))
            })
        };
        let mut best: Option<Choice> = None;
        let mut choose = |ideal: f64, guide: Guide| {
            let delta = if self.integer && !point {
                ideal.round()
            } else {
                ideal
            };
            let distance = ideal.abs();
            if distance > radius || delta < allowed.0 || delta > allowed.1 {
                return;
            }
            // Keep labeled gaps equal in the committed pixel coordinates.
            if matches!(guide, Guide::Gap { .. }) && (delta - ideal).abs() > 0.001 {
                return;
            }
            if best.is_none_or(|best| {
                distance < best.distance
                    || distance == best.distance
                        && matches!(guide, Guide::Gap { .. })
                        && !matches!(best.guide, Guide::Gap { .. })
            }) {
                best = Some(Choice {
                    delta,
                    guide,
                    distance,
                });
            }
        };
        for (reference, canvas) in
            std::iter::once((self.canvas(), true)).chain(objects().map(|object| (object, false)))
        {
            let (near, far) = span(reference, a);
            let middle = center((near, far));
            let own_middle = center((low, high));
            let mut align = |from, coordinate| {
                choose(
                    coordinate - from,
                    Guide::Align {
                        coordinate,
                        reference,
                    },
                );
            };
            align(own_middle, middle);
            align(low, near);
            align(high, far);
            if !canvas && !point {
                align(low, far);
                align(high, near);
            }
        }
        if point || high <= low {
            return best;
        }

        let cross = 1 - a;
        let overlaps = |region: Region, other: Region| {
            let (lo, hi) = span(region, cross);
            let (other_low, other_high) = span(other, cross);
            lo < other_high && other_low < hi
        };
        let before = |region: Region, tolerance: f64| {
            let (edge, _) = span(region, a);
            objects()
                .filter(|&object| overlaps(region, object))
                .filter(|&object| {
                    let range = span(object, a);
                    range.1 <= edge + tolerance && range.0 < edge
                })
                .max_by(|&left, &right| span(left, a).1.total_cmp(&span(right, a).1))
        };
        let after = |region: Region, tolerance: f64| {
            let (_, edge) = span(region, a);
            objects()
                .filter(|&object| overlaps(region, object))
                .filter(|&object| {
                    let range = span(object, a);
                    range.0 >= edge - tolerance && range.1 > edge
                })
                .min_by(|&left, &right| span(left, a).0.total_cmp(&span(right, a).0))
        };
        let previous = before(moving, radius);
        let next = after(moving, radius);
        if let Some(inner) = previous
            && let Some(outer) = before(inner, 0.0)
        {
            let gap = span(inner, a).0 - span(outer, a).1;
            if gap > 0.0 {
                choose(
                    span(inner, a).1 + gap - low,
                    Guide::Gap {
                        first: outer,
                        second: inner,
                        moving_slot: 2,
                    },
                );
            }
        }
        if let Some(inner) = next
            && let Some(outer) = after(inner, 0.0)
        {
            let gap = span(outer, a).0 - span(inner, a).1;
            if gap > 0.0 {
                choose(
                    span(inner, a).0 - gap - high,
                    Guide::Gap {
                        first: inner,
                        second: outer,
                        moving_slot: 0,
                    },
                );
            }
        }
        if let (Some(first), Some(second)) = (previous, next) {
            let end = span(first, a).1;
            let gap = (span(second, a).0 - end - (high - low)) * 0.5;
            if gap > 0.0 {
                choose(
                    end + gap - low,
                    Guide::Gap {
                        first,
                        second,
                        moving_slot: 1,
                    },
                );
            }
        }
        best
    }

    pub fn point(&self, point: Position) -> (Position, Guides) {
        let marker = Region {
            low: point,
            high: point,
        };
        let (delta, guides) = self.translate_inner(marker, marker, None, true);
        ((point.0 + delta.0, point.1 + delta.1), guides)
    }

    pub fn insertion_anchor(&self, point: Position) -> (Position, Guides) {
        let marker = Region {
            low: point,
            high: point,
        };
        let room = if self.integer { 1.0 } else { 0.001 };
        let constraint = Region {
            low: point,
            high: (
                (point.0 + room).min(self.size.0),
                (point.1 + room).min(self.size.1),
            ),
        };
        let (delta, guides) = self.translate_inner(marker, constraint, None, true);
        ((point.0 + delta.0, point.1 + delta.1), guides)
    }

    pub fn translate(
        &self,
        moving: Region,
        constraint: Region,
        ignore: Option<Region>,
    ) -> (Position, Guides) {
        self.translate_inner(moving, constraint, ignore, false)
    }

    fn translate_inner(
        &self,
        moving: Region,
        constraint: Region,
        ignore: Option<Region>,
        point: bool,
    ) -> (Position, Guides) {
        let mut resolved = moving;
        let mut delta = [0.0, 0.0];
        let mut axes = [None, None];
        for a in 0..2 {
            let (lo, hi) = span(constraint, a);
            let allowed = (-lo, axis(self.size, a) - hi);
            if let Some(choice) = self.closest(a, resolved, allowed, ignore, point) {
                delta[a] = choice.delta;
                axes[a] = Some(choice.guide);
                resolved = offset(moving, (delta[0], delta[1]));
            }
        }
        ((delta[0], delta[1]), Guides::new(resolved, axes))
    }

    pub fn corner(&self, start: Position, end: Position) -> (Position, Guides) {
        self.selection_corner(start, end, None)
    }

    pub fn selection_corner(
        &self,
        start: Position,
        end: Position,
        ignored: Option<Region>,
    ) -> (Position, Guides) {
        let marker = Region {
            low: end,
            high: end,
        };
        let (delta, mut guides) = self.translate_inner(marker, marker, ignored, true);
        let end = (end.0 + delta.0, end.1 + delta.1);
        if guides.moving.is_some() {
            guides.moving = Region::between(start, end).or(guides.moving);
        }
        (end, guides)
    }

    pub fn aspect(&self, region: Region, ratio: f64) -> (Region, Guides) {
        let point = region.high;
        let marker = Region {
            low: point,
            high: point,
        };
        let choices = [0, 1].map(|a| {
            self.closest(
                a,
                marker,
                (-axis(point, a), axis(self.size, a) - axis(point, a)),
                None,
                true,
            )
        });
        let (x, y) = region.low;
        let mut best: Option<(Region, usize, f64)> = None;
        for (a, choice) in choices.into_iter().enumerate() {
            let Some(choice) = choice else { continue };
            let target = axis(point, a) + choice.delta;
            let width = if a == 0 {
                target - x
            } else {
                (target - y) * ratio
            };
            let height = width / ratio;
            let round = |value: f64| if self.integer { value.round() } else { value };
            let (width, height) = (round(width), round(height));
            let high = (x + width, y + height);
            let error =
                ((high.0 - point.0) / self.radius.0).hypot((high.1 - point.1) / self.radius.1);
            if width > 0.0
                && height > 0.0
                && high.0 <= self.size.0
                && high.1 <= self.size.1
                && error <= 1.0
                && best.is_none_or(|(_, _, old)| error < old)
            {
                best = Some((
                    Region {
                        low: region.low,
                        high,
                    },
                    a,
                    error,
                ));
            }
        }
        let Some((region, primary, _)) = best else {
            return (region, Guides::default());
        };
        let mut axes = [None, None];
        for (a, choice) in choices.into_iter().enumerate() {
            if let Some(Guide::Align {
                coordinate,
                reference,
            }) = choice.map(|choice| choice.guide)
                && (a == primary || (axis(region.high, a) - coordinate).abs() < 0.001)
            {
                axes[a] = Some(Guide::Align {
                    coordinate,
                    reference,
                });
            }
        }
        (region, Guides::new(region, axes))
    }
}

fn retain_objects(objects: &mut Vec<Region>, size: Position) {
    objects.retain(|region| !(region.low == (0.0, 0.0) && region.high == size));
    if objects.len() > MAX_OBJECTS {
        let area =
            |region: &Region| (region.high.0 - region.low.0) * (region.high.1 - region.low.1);
        objects.select_nth_unstable_by(MAX_OBJECTS, |a, b| area(b).total_cmp(&area(a)));
        objects.truncate(MAX_OBJECTS);
    }
}

pub(super) fn vector_objects(tree: &usvg::Tree, size: Position) -> Vec<Region> {
    let mut groups = vec![tree.root()];
    let canvas = Region {
        low: (0.0, 0.0),
        high: size,
    };
    let mut objects = Vec::new();
    while let Some(group) = groups.pop() {
        for node in group.children() {
            if let usvg::Node::Group(group) = node {
                groups.push(group);
                continue;
            }
            let bounds = node.abs_stroke_bounding_box();
            let region = Region {
                low: (f64::from(bounds.left()), f64::from(bounds.top())),
                high: (f64::from(bounds.right()), f64::from(bounds.bottom())),
            };
            if intersection(canvas, region).is_some() {
                objects.push(region);
            }
        }
    }
    retain_objects(&mut objects, size);
    objects
}

pub(super) fn raster_objects(image: &RgbaImage) -> Vec<Region> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Vec::new();
    }
    // Bound the work for large bitmaps. Typical canvases use one sample per pixel.
    let step = width.max(height).div_ceil(1280);
    let (cols, rows) = (
        width.div_ceil(step) as usize,
        height.div_ceil(step) as usize,
    );
    let sample = |x: usize, y: usize| {
        image
            .get_pixel(
                (x as u32 * step).min(width - 1),
                (y as u32 * step).min(height - 1),
            )
            .0
    };
    let mut border = HashMap::new();
    for x in 0..cols {
        for y in [0, rows - 1] {
            *border.entry(sample(x, y)).or_insert(0usize) += 1;
        }
    }
    for y in 0..rows {
        for x in [0, cols - 1] {
            *border.entry(sample(x, y)).or_insert(0usize) += 1;
        }
    }
    let transparent_border = border.keys().any(|pixel| pixel[3] < 32);
    let background = border
        .into_iter()
        .max_by_key(|&(pixel, count)| (count, pixel))
        .filter(|&(pixel, count)| pixel[3] >= 32 && count * 5 >= (cols + rows) * 6)
        .map(|(color, _)| color);
    if !transparent_border && background.is_none() {
        return Vec::new();
    }

    let foreground = |pixel: [u8; 4]| {
        pixel[3] >= 24
            && background.is_none_or(|background| {
                pixel[..3]
                    .iter()
                    .zip(background)
                    .any(|(&a, b)| a.abs_diff(b) > 16)
            })
    };
    let mut mask = vec![false; cols * rows];
    for y in 0..rows {
        for x in 0..cols {
            mask[y * cols + x] = foreground(sample(x, y));
        }
    }
    let mut stack = Vec::new();
    let mut objects = Vec::new();
    for index in 0..mask.len() {
        if !mask[index] {
            continue;
        }
        mask[index] = false;
        stack.push(index);
        let (mut left, mut right, mut top, mut bottom) = (cols, 0, rows, 0);
        while let Some(pixel) = stack.pop() {
            let (x, y) = (pixel % cols, pixel / cols);
            (left, right, top, bottom) = (left.min(x), right.max(x), top.min(y), bottom.max(y));
            let mut visit = |next| {
                if mask[next] {
                    mask[next] = false;
                    stack.push(next);
                }
            };
            if x > 0 {
                visit(pixel - 1);
            }
            if x + 1 < cols {
                visit(pixel + 1);
            }
            if y > 0 {
                visit(pixel - cols);
            }
            if y + 1 < rows {
                visit(pixel + cols);
            }
        }
        if left == right && top == bottom {
            continue;
        }
        let position = |x: usize, y: usize| {
            (
                f64::from((x as u32 * step).min(width)),
                f64::from((y as u32 * step).min(height)),
            )
        };
        objects.push(Region {
            low: position(left, top),
            high: position(right + 1, bottom + 1),
        });
    }
    retain_objects(&mut objects, (f64::from(width), f64::from(height)));
    objects
}

impl Guides {
    fn new(region: Region, axes: [Option<Guide>; 2]) -> Self {
        Self {
            moving: axes.iter().any(Option::is_some).then_some(region),
            axes,
        }
    }

    pub fn paint(self, dc: Handle, area: Rect, target: Rect, size: Position, palette: Paint) {
        let Some(moving) = self.moving else { return };
        let px = |n: i32| (n * palette.dpi / 96).max(1);
        let point = |a: usize, axis: f64, cross: f64| {
            let (x, y) = if a == 0 { (axis, cross) } else { (cross, axis) };
            Point {
                x: target.left + (x / size.0 * f64::from(target.width())).round() as i32,
                y: target.top + (y / size.1 * f64::from(target.height())).round() as i32,
            }
        };
        let segment = |a: Point, b: Point| {
            let rect = Rect {
                left: a.x.min(b.x).max(area.left),
                top: a.y.min(b.y).max(area.top),
                right: (a.x.max(b.x) + px(1)).min(area.right),
                bottom: (a.y.max(b.y) + px(1)).min(area.bottom),
            };
            if rect.width() > 0 && rect.height() > 0 {
                fill_color(dc, rect, GUIDE_COLOR);
            }
        };
        let cross_mark = |p: Point| {
            segment(
                Point {
                    x: p.x - px(3),
                    y: p.y,
                },
                Point {
                    x: p.x + px(3),
                    y: p.y,
                },
            );
            segment(
                Point {
                    x: p.x,
                    y: p.y - px(3),
                },
                Point {
                    x: p.x,
                    y: p.y + px(3),
                },
            );
        };
        for (a, guide) in self.axes.into_iter().enumerate() {
            let cross = 1 - a;
            match guide {
                Some(Guide::Align {
                    coordinate,
                    reference,
                }) => {
                    let (lo, hi) = span(moving, cross);
                    let (from, to) = span(reference, cross);
                    segment(
                        point(a, coordinate, lo.min(from)),
                        point(a, coordinate, hi.max(to)),
                    );
                    for cross in [from, to, center((lo, hi))] {
                        cross_mark(point(a, coordinate, cross));
                    }
                }
                Some(Guide::Gap {
                    first,
                    second,
                    moving_slot,
                }) => {
                    let ordered = match moving_slot {
                        0 => [moving, first, second],
                        1 => [first, moving, second],
                        _ => [first, second, moving],
                    };
                    for pair in ordered.windows(2) {
                        let from = span(pair[0], a).1;
                        let to = span(pair[1], a).0;
                        let left = span(pair[0], cross);
                        let right = span(pair[1], cross);
                        let level = (left.0.max(right.0) + left.1.min(right.1)) * 0.5;
                        segment(point(a, from, level), point(a, to, level));
                        cross_mark(point(a, from, level));
                        cross_mark(point(a, to, level));
                        let p = point(a, (from + to) * 0.5, level);
                        let label = if (to - from - (to - from).round()).abs() < 0.05 {
                            format!("{:.0}", to - from)
                        } else {
                            format!("{:.1}", to - from)
                        };
                        let w = text_width(dc, &label, palette.font) + px(10);
                        let h = px(19);
                        if area.width() >= w && area.height() >= h && area.has(p) {
                            let x = if a == 0 { p.x - w / 2 } else { p.x + px(5) };
                            let y = if a == 0 { p.y + px(5) } else { p.y - h / 2 };
                            let rect = Rect::from_size(
                                x.clamp(area.left, area.right - w),
                                y.clamp(area.top, area.bottom - h),
                                w,
                                h,
                            );
                            fill_rounded(dc, rect, px(3), GUIDE_COLOR);
                            draw_label(dc, rect, &label, palette.font, 0x00171311, true);
                        }
                    }
                }
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(left: f64, top: f64, right: f64, bottom: f64) -> Region {
        Region {
            low: (left, top),
            high: (right, bottom),
        }
    }

    fn scene(objects: &[Region]) -> Scene<'_> {
        Scene {
            size: (400.0, 240.0),
            radius: (7.0, 7.0),
            objects,
            integer: true,
        }
    }

    #[test]
    fn centers_and_corners_snap_to_canvas_and_objects() {
        let canvas = scene(&[]);
        let almost_center = region(164.0, 97.0, 226.0, 137.0);
        let (delta, guides) = canvas.translate(almost_center, almost_center, None);
        assert_eq!(delta, (5.0, 3.0));
        assert!(matches!(
            guides.axes[0],
            Some(Guide::Align {
                coordinate: 200.0,
                ..
            })
        ));
        assert!(matches!(
            guides.axes[1],
            Some(Guide::Align {
                coordinate: 120.0,
                ..
            })
        ));
        let almost_corner = region(344.0, 191.0, 396.0, 237.0);
        assert_eq!(
            canvas.translate(almost_corner, almost_corner, None).0,
            (4.0, 3.0)
        );
        let (corner, _) = canvas.corner((20.0, 20.0), (396.0, 237.0));
        assert_eq!(corner, (400.0, 240.0));
        let (anchor, _) = canvas.insertion_anchor((396.0, 237.0));
        assert_eq!(anchor, (396.0, 237.0));

        let object = region(102.0, 80.0, 129.0, 133.0);
        let moving = region(46.0, 77.0, 97.0, 128.0);
        assert_eq!(
            scene(&[object]).translate(moving, moving, None).0,
            (5.0, 3.0)
        );
    }

    #[test]
    fn equal_gaps_work_before_between_and_after_other_objects() {
        let first = region(10.0, 60.0, 50.0, 100.0);
        let second = region(102.0, 60.0, 142.0, 100.0);
        let moving = region(189.0, 62.0, 229.0, 102.0);
        let anchors = [first, second, moving];
        let (delta, guides) = scene(&anchors).translate(moving, moving, Some(moving));
        assert_eq!(delta, (5.0, -2.0));
        assert_eq!(
            guides.axes[0],
            Some(Guide::Gap {
                first,
                second,
                moving_slot: 2
            })
        );
        let midpoint = region(60.0, 62.0, 90.0, 102.0);
        assert_eq!(
            scene(&anchors[..2]).translate(midpoint, midpoint, None).0,
            (1.0, -2.0)
        );

        let anchors = [
            region(32.0, 60.0, 80.0, 100.0),
            region(32.0, 152.0, 80.0, 197.0),
        ];
        let moving = region(35.0, 7.0, 83.0, 11.0);
        let (delta, guide) = scene(&anchors).translate(moving, moving, None);
        assert_eq!(delta, (-3.0, -3.0));
        assert!(matches!(
            guide.axes[1],
            Some(Guide::Gap { moving_slot: 0, .. })
        ));
    }

    #[test]
    fn image_sizing_keeps_aspect_and_uses_the_snapped_corner() {
        let object = region(95.0, 15.0, 130.0, 35.0);
        let raw = region(20.0, 30.0, 92.0, 66.0);
        let (snapped, guide) = scene(&[object]).aspect(raw, 2.0);
        assert_eq!(snapped, region(20.0, 30.0, 95.0, 68.0));
        assert!(matches!(
            guide.axes[0],
            Some(Guide::Align {
                coordinate: 95.0,
                ..
            })
        ));
    }

    #[test]
    fn detects_raster_objects_and_uses_the_content_inside_a_padded_selection() {
        use image::Rgba;
        let shapes = [
            region(20.0, 10.0, 40.0, 26.0),
            region(92.0, 10.0, 116.0, 26.0),
        ];
        for background in [Rgba([0; 4]), Rgba([230, 230, 230, 255])] {
            let image = RgbaImage::from_fn(140, 55, |x, y| {
                if shapes
                    .iter()
                    .any(|shape| shape.contains((f64::from(x), f64::from(y))))
                {
                    Rgba([1, 1, 1, 255])
                } else {
                    background
                }
            });
            let detected = raster_objects(&image);
            assert_eq!(detected, shapes);
            let padded = region(6.0, 2.0, 47.0, 30.0);
            assert_eq!(selection_subject(&detected, padded, true), shapes[0]);
        }
    }

    #[test]
    fn svg_guides_use_rendered_bounds_and_paint_the_active_gap() -> io::Result<()> {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="240" viewBox="0 0 200 120">
            <rect width="200" height="120" fill="#ddd"/>
            <g transform="translate(5 30)">
                <rect width="20" height="20"/>
                <rect x="46" width="20" height="20"/>
            </g></svg>"##;
        let tree = parse_svg(source)?;
        let objects = vector_objects(&tree, svg_size(&tree));
        assert_eq!(
            objects,
            [
                region(10.0, 60.0, 50.0, 100.0),
                region(102.0, 60.0, 142.0, 100.0)
            ]
        );
        let moving = region(189.0, 62.0, 229.0, 102.0);
        let (delta, guides) = scene(&objects).translate(moving, moving, None);
        assert_eq!(delta, (5.0, -2.0));
        let palette = Paint::new(&Settings::default(), 96, 0);
        let area = Rect::from_size(0, 0, 400, 240);
        let calc = |x, y| {
            rendered_pixel(Point { x, y }, |dc| {
                fill_color(dc, area, 0);
                guides.paint(dc, area, area, (400.0, 240.0), palette);
            })
        };
        let distance_line = calc(76, 80);
        let distance_badge = calc(76, 86);
        let aligned_center = calc(15, 80);
        palette.release();
        assert_eq!(distance_line?, GUIDE_COLOR);
        assert_eq!(distance_badge?, GUIDE_COLOR);
        assert_eq!(aligned_center?, GUIDE_COLOR);
        Ok(())
    }
}
