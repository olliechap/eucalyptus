//! A box tree over a composite's parts: made once, walked without a stack.

use super::vec::{v, V};

/// A box in a composite's own axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
    pub low: V,
    pub high: V,
}

impl Bounds {
    pub const NOTHING: Bounds = Bounds {
        low: v(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        high: v(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };

    pub fn of(points: impl IntoIterator<Item = V>) -> Bounds {
        points.into_iter().fold(Bounds::NOTHING, |b, p| Bounds {
            low: v(b.low.x.min(p.x), b.low.y.min(p.y), b.low.z.min(p.z)),
            high: v(b.high.x.max(p.x), b.high.y.max(p.y), b.high.z.max(p.z)),
        })
    }

    pub fn grown(self, by: f64) -> Bounds {
        let by = v(by, by, by);
        Bounds {
            low: self.low - by,
            high: self.high + by,
        }
    }

    pub fn meets(&self, o: &Bounds) -> bool {
        self.low.x <= o.high.x
            && o.low.x <= self.high.x
            && self.low.y <= o.high.y
            && o.low.y <= self.high.y
            && self.low.z <= o.high.z
            && o.low.z <= self.high.z
    }

    pub fn centre(&self) -> V {
        (self.low + self.high) * 0.5
    }
}

#[derive(Clone, Copy, Debug)]
struct Node {
    low: [f32; 3],
    high: [f32; 3],
    /// The next node when this one's box is missed. The next node when it is met is the next in line.
    skip: u32,
    /// A leaf's parts, a run of [`Tree::parts`]; none for a branch.
    first: u32,
    count: u32,
}

/// Parts to a leaf, at most.
const LEAF: usize = 4;

#[derive(Clone, Debug, Default)]
pub(crate) struct Tree {
    nodes: Vec<Node>,
    parts: Vec<u32>,
    /// The box of each of `parts`, in their order.
    boxes: Vec<[[f32; 3]; 2]>,
}

/// Outwards to an `f32`, so rounding never loses a part.
fn narrowed(b: &Bounds) -> [[f32; 3]; 2] {
    [
        [b.low.x, b.low.y, b.low.z].map(|c| (c as f32).next_down()),
        [b.high.x, b.high.y, b.high.z].map(|c| (c as f32).next_up()),
    ]
}

fn widened([low, high]: [[f32; 3]; 2]) -> Bounds {
    let wide = |p: [f32; 3]| v(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    Bounds {
        low: wide(low),
        high: wide(high),
    }
}

impl Tree {
    /// How many bytes its nodes, parts and boxes take.
    pub fn memory_bytes(&self) -> usize {
        size_of_val(&*self.nodes) + size_of_val(&*self.parts) + size_of_val(&*self.boxes)
    }

    /// Halves the parts by the middle of their boxes along the longest side, down to leaves of
    /// [`LEAF`].
    pub fn new(boxes: &[Bounds]) -> Tree {
        let mut tree = Tree {
            nodes: Vec::new(),
            parts: (0..boxes.len() as u32).collect(),
            boxes: Vec::new(),
        };
        if !boxes.is_empty() {
            tree.split(boxes, 0, boxes.len());
        }
        let own = tree.parts.iter().map(|i| narrowed(&boxes[*i as usize]));
        tree.boxes = own.collect();
        tree
    }

    fn split(&mut self, boxes: &[Bounds], first: usize, end: usize) {
        let run = &mut self.parts[first..end];
        let all = Bounds::of(run.iter().flat_map(|i| {
            let b = boxes[*i as usize];
            [b.low, b.high]
        }));
        let here = self.nodes.len();
        let [low, high] = narrowed(&all);
        self.nodes.push(Node {
            low,
            high,
            skip: 0,
            first: first as u32,
            count: 0,
        });
        if run.len() <= LEAF {
            self.nodes[here].count = run.len() as u32;
        } else {
            let middle = |i: u32| boxes[i as usize].centre();
            let spread = Bounds::of(run.iter().map(|i| middle(*i)));
            let size = spread.high - spread.low;
            let axis = if size.x >= size.y && size.x >= size.z {
                0
            } else if size.y >= size.z {
                1
            } else {
                2
            };
            let half = run.len() / 2;
            run.select_nth_unstable_by(half, |a, b| {
                let (p, q) = (middle(*a).get(axis), middle(*b).get(axis));
                p.total_cmp(&q).then(a.cmp(b))
            });
            self.split(boxes, first, first + half);
            self.split(boxes, first + half, end);
        }
        self.nodes[here].skip = self.nodes.len() as u32;
    }

    /// Calls `each` with every part whose box meets `bounds`.
    pub fn walk(&self, bounds: &Bounds, each: &mut impl FnMut(u32)) {
        let mut at = 0;
        while let Some(node) = self.nodes.get(at) {
            if widened([node.low, node.high]).meets(bounds) {
                let run = node.first as usize..(node.first + node.count) as usize;
                for (i, own) in self.parts[run.clone()].iter().zip(&self.boxes[run]) {
                    if node.count == 1 || widened(*own).meets(bounds) {
                        each(*i);
                    }
                }
                at += 1;
            } else {
                at = node.skip as usize;
            }
        }
    }
}
