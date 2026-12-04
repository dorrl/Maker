use crate::win::{Point, Rect};

#[derive(Clone)]
pub(super) enum PaneTree {
    Pane(usize),
    Split {
        divider: usize,
        stacked: bool,
        ratio: i32,
        first: Box<Self>,
        second: Box<Self>,
    },
}

#[derive(Clone, Copy)]
pub(super) struct Divider {
    pub id: usize,
    pub stacked: bool,
    pub rect: Rect,
    pub area: Rect,
}

#[derive(Default)]
pub(super) struct PaneLayout {
    pub panes: Vec<(usize, Rect)>,
    pub dividers: Vec<Divider>,
}

impl PaneTree {
    pub fn new(pane: usize) -> Self {
        Self::Pane(pane)
    }

    pub fn groups(&self) -> Vec<usize> {
        let mut groups = Vec::new();
        self.collect_groups(&mut groups);
        groups
    }

    fn collect_groups(&self, groups: &mut Vec<usize>) {
        match self {
            Self::Pane(group) => groups.push(*group),
            Self::Split { first, second, .. } => {
                first.collect_groups(groups);
                second.collect_groups(groups);
            }
        }
    }

    pub fn contains(&self, pane: usize) -> bool {
        match self {
            Self::Pane(group) => *group == pane,
            Self::Split { first, second, .. } => first.contains(pane) || second.contains(pane),
        }
    }

    pub fn split(
        &mut self,
        target: usize,
        new_pane: usize,
        divider: usize,
        stacked: bool,
        after: bool,
    ) -> bool {
        if self.contains(new_pane) || self.has_divider(divider) {
            return false;
        }
        self.split_leaf(target, new_pane, divider, stacked, after)
    }

    pub(super) fn split_root(
        &mut self,
        new_pane: usize,
        divider: usize,
        stacked: bool,
        after: bool,
        ratio: i32,
    ) {
        debug_assert!(!self.contains(new_pane) && !self.has_divider(divider));
        let previous = std::mem::replace(self, Self::Pane(new_pane));
        let (first, second) = if after {
            (previous, Self::Pane(new_pane))
        } else {
            (Self::Pane(new_pane), previous)
        };
        *self = Self::Split {
            divider,
            stacked,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        };
    }

    fn split_leaf(
        &mut self,
        target: usize,
        new_pane: usize,
        divider: usize,
        stacked: bool,
        after: bool,
    ) -> bool {
        match self {
            Self::Pane(group) if *group == target => {
                let (first, second) = if after {
                    (target, new_pane)
                } else {
                    (new_pane, target)
                };
                *self = Self::Split {
                    divider,
                    stacked,
                    ratio: 50,
                    first: Box::new(Self::Pane(first)),
                    second: Box::new(Self::Pane(second)),
                };
                true
            }
            Self::Pane(_) => false,
            Self::Split { first, second, .. } => {
                first.split_leaf(target, new_pane, divider, stacked, after)
                    || second.split_leaf(target, new_pane, divider, stacked, after)
            }
        }
    }

    pub(super) fn has_divider(&self, id: usize) -> bool {
        match self {
            Self::Pane(_) => false,
            Self::Split {
                divider,
                first,
                second,
                ..
            } => *divider == id || first.has_divider(id) || second.has_divider(id),
        }
    }

    pub(super) fn remap_panes(&mut self, map: &impl Fn(usize) -> usize) {
        match self {
            Self::Pane(id) => *id = map(*id),
            Self::Split { first, second, .. } => {
                first.remap_panes(map);
                second.remap_panes(map);
            }
        }
    }

    pub(super) fn remap_dividers(&mut self, ids: &mut impl Iterator<Item = usize>) {
        if let Self::Split {
            divider,
            first,
            second,
            ..
        } = self
        {
            *divider = ids.next().expect("each split has a free divider");
            first.remap_dividers(ids);
            second.remap_dividers(ids);
        }
    }

    pub fn remove(&mut self, pane: usize) -> bool {
        let Self::Split { first, second, .. } = self else {
            return false;
        };
        let survivor = if matches!(**first, Self::Pane(group) if group == pane) {
            second
        } else if matches!(**second, Self::Pane(group) if group == pane) {
            first
        } else {
            return first.remove(pane) || second.remove(pane);
        };
        *self = *std::mem::replace(survivor, Box::new(Self::Pane(pane)));
        true
    }

    pub fn layout(&self, area: Rect, gap: i32) -> PaneLayout {
        let mut layout = PaneLayout::default();
        self.place(area, gap, &mut layout);
        layout
    }

    fn place(&self, area: Rect, gap: i32, layout: &mut PaneLayout) {
        match self {
            Self::Pane(group) => layout.panes.push((*group, area)),
            Self::Split {
                divider,
                stacked,
                ratio,
                first,
                second,
            } => {
                let size = if *stacked {
                    area.height()
                } else {
                    area.width()
                };
                let actual_gap = gap.clamp(0, size);
                let offset =
                    (i64::from(size - actual_gap) * i64::from((*ratio).clamp(0, 100)) / 100) as i32;
                let (before, bar, after) = if *stacked {
                    let middle = area.top + offset;
                    (
                        Rect {
                            bottom: middle,
                            ..area
                        },
                        Rect {
                            top: middle,
                            bottom: middle + actual_gap,
                            ..area
                        },
                        Rect {
                            top: middle + actual_gap,
                            ..area
                        },
                    )
                } else {
                    let middle = area.left + offset;
                    (
                        Rect {
                            right: middle,
                            ..area
                        },
                        Rect {
                            left: middle,
                            right: middle + actual_gap,
                            ..area
                        },
                        Rect {
                            left: middle + actual_gap,
                            ..area
                        },
                    )
                };
                layout.dividers.push(Divider {
                    id: *divider,
                    stacked: *stacked,
                    rect: bar,
                    area,
                });
                first.place(before, gap, layout);
                second.place(after, gap, layout);
            }
        }
    }

    pub fn set_ratio(&mut self, id: usize, ratio: i32) -> bool {
        match self {
            Self::Pane(_) => false,
            Self::Split {
                divider,
                ratio: current,
                ..
            } if *divider == id => {
                let ratio = ratio.clamp(18, 82);
                if *current == ratio {
                    return false;
                }
                *current = ratio;
                true
            }
            Self::Split { first, second, .. } => {
                first.set_ratio(id, ratio) || second.set_ratio(id, ratio)
            }
        }
    }

    pub fn resize(&mut self, divider: Divider, point: Point, gap: i32) -> bool {
        let (coord, start, size) = if divider.stacked {
            (point.y, divider.area.top, divider.area.height())
        } else {
            (point.x, divider.area.left, divider.area.width())
        };
        let gap = gap.clamp(0, size);
        let available = size - gap;
        if available == 0 {
            return false;
        }
        let offset = (i64::from(coord) - i64::from(start) - i64::from(gap / 2))
            .clamp(0, i64::from(available));
        self.set_ratio(divider.id, (offset * 100 / i64::from(available)) as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_splits_fill_their_parent_and_removal_promotes_the_sibling() {
        let mut tree = PaneTree::new(9);
        let area = Rect::from_size(10, 20, 610, 310);
        assert!(tree.split(9, 2, 42, false, true));
        assert!(tree.split(2, 3, 43, true, false));
        assert!(tree.split(9, 4, 44, true, true));
        assert_eq!(tree.groups(), [9, 4, 3, 2]);
        let layout = tree.layout(area, 10);
        let pane = |index| layout.panes[index];
        assert!(pane(0) == (9, Rect::from_size(10, 20, 300, 150)));
        assert!(pane(1) == (4, Rect::from_size(10, 180, 300, 150)));
        assert!(pane(2) == (3, Rect::from_size(320, 20, 300, 150)));
        assert!(pane(3) == (2, Rect::from_size(320, 180, 300, 150)));

        assert!(tree.remove(9));
        assert_eq!(tree.groups(), [4, 3, 2]);
        let layout = tree.layout(area, 10);
        assert!(layout.panes[0] == (4, Rect::from_size(10, 20, 300, 310)));
        assert_eq!(
            layout.dividers.iter().map(|d| d.id).collect::<Vec<_>>(),
            [42, 43]
        );
        assert!(tree.remove(4));
        assert!(tree.remove(3));
        assert!(!tree.remove(2));
        assert!(tree.layout(area, 10).panes[0] == (2, area));
    }

    #[test]
    fn resizing_a_nested_divider_uses_its_own_bounds() {
        let mut tree = PaneTree::new(0);
        assert!(tree.split(0, 1, 1, false, true));
        assert!(tree.split(1, 2, 2, false, true));
        assert!(!tree.split(1, 2, 3, false, true));
        assert!(!tree.split(1, 3, 2, false, true));
        let area = Rect::from_size(0, 0, 510, 300);
        let old = tree.layout(area, 10);
        assert!(tree.resize(old.dividers[1], Point { x: 325, y: 100 }, 10));
        let adjusted = tree.layout(area, 10);
        assert!(old.panes[0] == adjusted.panes[0]);
        assert!(old.dividers[0].rect == adjusted.dividers[0].rect);
        assert!(adjusted.dividers[1].rect.left == 320);
    }
}
