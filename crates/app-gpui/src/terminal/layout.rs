use gpui::{Bounds, Pixels, Point, point, px, size};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum Layout {
    Pane(usize),
    Split {
        stacked: bool,
        ratio: f32,
        children: Box<[Layout; 2]>,
    },
}

#[derive(Clone)]
pub(super) struct Divider {
    pub path: Vec<usize>,
    pub area: Bounds<Pixels>,
    pub stacked: bool,
    pub bar: Bounds<Pixels>,
}

impl Layout {
    pub fn split(&mut self, index: usize, new: usize, stacked: bool) {
        match self {
            Self::Pane(n) if *n == index => {
                *self = Self::Split {
                    stacked,
                    ratio: 0.5,
                    children: Box::new([Self::Pane(index), Self::Pane(new)]),
                }
            }
            Self::Pane(_) => {}
            Self::Split { children, .. } => {
                for child in children.iter_mut() {
                    child.split(index, new, stacked)
                }
            }
        }
    }

    pub fn remove(self, index: usize) -> Option<Self> {
        match self {
            Self::Pane(i) if i == index => None,
            Self::Pane(i) => Some(Self::Pane(if i > index { i - 1 } else { i })),
            Self::Split {
                stacked,
                ratio,
                children,
            } => {
                let [a, b] = *children;
                match (a.remove(index), b.remove(index)) {
                    (Some(a), Some(b)) => Some(Self::Split {
                        stacked,
                        ratio,
                        children: Box::new([a, b]),
                    }),
                    (a, b) => a.or(b),
                }
            }
        }
    }
    pub fn valid(&self, n: usize) -> bool {
        fn check(node: &Layout, seen: &mut [bool]) -> bool {
            match node {
                Layout::Pane(i) => *i < seen.len() && !std::mem::replace(&mut seen[*i], true),
                Layout::Split {
                    ratio, children, ..
                } => (0.0..1.0).contains(ratio) && children.iter().all(|c| check(c, seen)),
            }
        }
        let mut seen = vec![false; n];
        check(self, &mut seen) && seen.iter().all(|x| *x)
    }
    pub fn resize(&mut self, divider: &Divider, p: Point<Pixels>) {
        let mut node = self;
        for &i in &divider.path {
            let Self::Split { children, .. } = node else {
                return;
            };
            node = &mut children[i];
        }
        if let Self::Split { ratio, stacked, .. } = node {
            let b = divider.area;
            let (pos, span, min) = if *stacked {
                (p.y - b.top(), b.size.height, px(62.))
            } else {
                (p.x - b.left(), b.size.width, px(108.))
            };
            if span > px(0.) {
                let edge = (min / span).min(0.5);
                *ratio = (pos / span).clamp(edge, 1. - edge);
            }
        }
    }

    pub fn arrange(
        &self,
        b: Bounds<Pixels>,
        path: &mut Vec<usize>,
        panes: &mut Vec<(usize, Bounds<Pixels>)>,
        bars: &mut Vec<Divider>,
    ) {
        match self {
            Self::Pane(i) => panes.push((*i, b)),
            Self::Split {
                stacked,
                ratio,
                children,
            } => {
                let (w, h) = (b.size.width, b.size.height);
                let (a, c, bar) = if *stacked {
                    let y = (h * *ratio).round();
                    (
                        Bounds::new(b.origin, size(w, y)),
                        Bounds::new(point(b.left(), b.top() + y), size(w, h - y)),
                        Bounds::new(point(b.left(), b.top() + y - px(3.)), size(w, px(6.))),
                    )
                } else {
                    let x = (w * *ratio).round();
                    (
                        Bounds::new(b.origin, size(x, h)),
                        Bounds::new(point(b.left() + x, b.top()), size(w - x, h)),
                        Bounds::new(point(b.left() + x - px(3.), b.top()), size(px(6.), h)),
                    )
                };
                bars.push(Divider {
                    path: path.clone(),
                    area: b,
                    stacked: *stacked,
                    bar,
                });
                for (i, area) in [a, c].into_iter().enumerate() {
                    path.push(i);
                    children[i].arrange(area, path, panes, bars);
                    path.pop();
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_split_resize_close_preserves_sibling() {
        let mut tree = Layout::Pane(0);
        tree.split(0, 1, false);
        tree.split(1, 2, true);
        let bounds = Bounds::new(point(px(0.), px(38.)), size(px(1000.), px(600.)));
        let (mut rects, mut bars) = (vec![], vec![]);
        tree.arrange(bounds, &mut vec![], &mut rects, &mut bars);
        assert_eq!(rects[2].1.origin, point(px(500.), px(338.)));
        tree.resize(&bars[0], point(px(645.), px(200.)));
        let tree = tree.remove(1).unwrap();
        assert!(tree.valid(2));
        rects.clear();
        tree.arrange(bounds, &mut vec![], &mut rects, &mut bars);
        assert_eq!(rects[0].1.size.width, px(645.));
        assert_eq!(rects[1].1.size.height, px(600.));
    }
}
