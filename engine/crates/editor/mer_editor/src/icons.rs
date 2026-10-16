//! Line icons drawn with the painter on a 24-unit grid, so they stay sharp at any scale and
//! need no icon font.

use std::f32::consts::{PI, TAU};

use egui::epaint::{CubicBezierShape, PathShape, PathStroke};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Leaf,
    Home,
    Tasks,
    World,
    Content,
    Changes,
    Agents,
    Engine,
    Settings,
    Search,
    Plus,
    Play,
    Sidebar,
    ChevronRight,
    Close,
    Copy,
    Refresh,
    Check,
    Folder,
    Image,
    Audio,
    Mesh,
    Data,
    Terminal,
    Contrast,
    Cursor,
    Move,
    Scale,
    Send,
    Info,
    Branch,
    Layers,
    Build,
    People,
    Review,
    Book,
    Chart,
    Signal,
    // Drawn by pages that are still being filled in.
    #[allow(dead_code)]
    Lock,
    #[allow(dead_code)]
    Pause,
    #[allow(dead_code)]
    Stop,
    #[allow(dead_code)]
    Map,
    #[allow(dead_code)]
    Flag,
}

struct Grid<'a> {
    painter: &'a Painter,
    rect: Rect,
    stroke: Stroke,
}

impl Grid<'_> {
    fn p(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + egui::vec2(x, y) * (self.rect.width() / 24.0)
    }

    fn s(&self, units: f32) -> f32 {
        units * self.rect.width() / 24.0
    }

    fn line(&self, points: &[(f32, f32)]) {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| self.p(x, y)).collect();
        self.painter.add(Shape::line(points, self.stroke));
    }

    fn closed(&self, points: &[(f32, f32)]) {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| self.p(x, y)).collect();
        self.painter.add(Shape::closed_line(points, self.stroke));
    }

    fn fill(&self, points: &[(f32, f32)]) {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| self.p(x, y)).collect();
        self.painter.add(Shape::convex_polygon(
            points,
            self.stroke.color,
            Stroke::NONE,
        ));
    }

    fn circle(&self, x: f32, y: f32, r: f32) {
        self.painter
            .circle_stroke(self.p(x, y), self.s(r), self.stroke);
    }

    fn dot(&self, x: f32, y: f32, r: f32) {
        self.painter
            .circle_filled(self.p(x, y), self.s(r), self.stroke.color);
    }

    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
        let rect = Rect::from_min_max(self.p(x0, y0), self.p(x1, y1));
        self.painter
            .rect_stroke(rect, self.s(r), self.stroke, egui::StrokeKind::Middle);
    }

    /// An arc around (x, y) from `start` to `end`, in radians clockwise from +x.
    fn arc(&self, x: f32, y: f32, r: f32, start: f32, end: f32) -> Vec<(f32, f32)> {
        let steps = ((end - start).abs() / 0.2).ceil().max(2.0) as usize;
        (0..=steps)
            .map(|i| {
                let angle = start + (end - start) * i as f32 / steps as f32;
                (x + r * angle.cos(), y + r * angle.sin())
            })
            .collect()
    }

    fn curve(&self, points: [(f32, f32); 4]) {
        self.painter.add(CubicBezierShape::from_points_stroke(
            points.map(|(x, y)| self.p(x, y)),
            false,
            Color32::TRANSPARENT,
            self.stroke,
        ));
    }
}

/// Paints `icon` to fill the square `rect`.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let size = rect.width().min(rect.height());
    let rect = Rect::from_center_size(rect.center(), egui::vec2(size, size));
    let g = Grid {
        painter,
        rect,
        stroke: Stroke::new((size / 24.0 * 1.9).max(1.15), color),
    };
    match icon {
        Icon::Leaf => leaf(&g, color),
        Icon::Home => {
            g.line(&[(3.0, 10.5), (12.0, 3.5), (21.0, 10.5)]);
            g.line(&[(5.5, 8.8), (5.5, 20.5), (18.5, 20.5), (18.5, 8.8)]);
            g.line(&[(10.0, 20.5), (10.0, 14.5), (14.0, 14.5), (14.0, 20.5)]);
        }
        Icon::Tasks => {
            g.rect(3.5, 3.5, 20.5, 20.5, 4.0);
            g.line(&[(8.0, 12.2), (11.0, 15.2), (16.5, 9.0)]);
        }
        Icon::World => {
            g.circle(12.0, 12.0, 9.0);
            g.line(&[(3.0, 12.0), (21.0, 12.0)]);
            let left = g.arc(18.5, 12.0, 10.5, PI * 0.82, PI * 1.18);
            let right = g.arc(5.5, 12.0, 10.5, -PI * 0.18, PI * 0.18);
            g.line(&left);
            g.line(&right);
        }
        Icon::Content => {
            g.rect(3.5, 3.5, 10.5, 10.5, 1.8);
            g.rect(13.5, 3.5, 20.5, 10.5, 1.8);
            g.rect(3.5, 13.5, 10.5, 20.5, 1.8);
            g.rect(13.5, 13.5, 20.5, 20.5, 1.8);
        }
        Icon::Changes | Icon::Branch => {
            g.circle(6.0, 18.0, 2.5);
            g.circle(6.0, 6.0, 2.5);
            g.circle(18.0, 6.0, 2.5);
            g.line(&[(6.0, 8.5), (6.0, 15.5)]);
            g.curve([(18.0, 8.5), (18.0, 13.0), (8.0, 11.0), (6.6, 15.6)]);
        }
        Icon::Agents => {
            sparkle(&g, 11.0, 13.0, 8.0);
            sparkle(&g, 19.0, 5.0, 3.0);
        }
        Icon::Engine => {
            g.rect(6.0, 6.0, 18.0, 18.0, 2.0);
            g.rect(9.5, 9.5, 14.5, 14.5, 0.8);
            for at in [9.0, 12.0, 15.0] {
                g.line(&[(at, 2.5), (at, 6.0)]);
                g.line(&[(at, 18.0), (at, 21.5)]);
                g.line(&[(2.5, at), (6.0, at)]);
                g.line(&[(18.0, at), (21.5, at)]);
            }
        }
        Icon::Settings => {
            g.circle(12.0, 12.0, 3.0);
            g.circle(12.0, 12.0, 7.2);
            for tooth in 0..8 {
                let angle = tooth as f32 * TAU / 8.0;
                let (sin, cos) = angle.sin_cos();
                g.line(&[
                    (12.0 + 7.2 * cos, 12.0 + 7.2 * sin),
                    (12.0 + 9.8 * cos, 12.0 + 9.8 * sin),
                ]);
            }
        }
        Icon::Search => {
            g.circle(10.5, 10.5, 6.5);
            g.line(&[(15.5, 15.5), (20.5, 20.5)]);
        }
        Icon::Plus => {
            g.line(&[(12.0, 5.0), (12.0, 19.0)]);
            g.line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        Icon::Play => g.fill(&[(7.0, 4.5), (19.5, 12.0), (7.0, 19.5)]),
        Icon::Sidebar => {
            g.rect(3.0, 4.0, 21.0, 20.0, 3.0);
            g.line(&[(9.5, 4.0), (9.5, 20.0)]);
        }
        Icon::ChevronRight => g.line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]),
        Icon::Close => {
            g.line(&[(6.5, 6.5), (17.5, 17.5)]);
            g.line(&[(17.5, 6.5), (6.5, 17.5)]);
        }
        Icon::Copy => {
            g.rect(9.0, 9.0, 20.5, 20.5, 2.5);
            g.line(&[
                (15.0, 5.5),
                (15.0, 4.8),
                (14.2, 3.5),
                (5.0, 3.5),
                (3.5, 5.0),
                (3.5, 14.2),
                (4.8, 15.0),
                (5.5, 15.0),
            ]);
        }
        Icon::Refresh => {
            let arc = g.arc(12.0, 12.0, 8.0, -PI * 0.25, PI * 1.45);
            g.line(&arc);
            g.line(&[(14.2, 3.0), (17.7, 6.3), (13.8, 8.6)]);
        }
        Icon::Check => g.line(&[(5.0, 12.5), (10.0, 17.5), (19.0, 7.0)]),
        Icon::Folder => g.closed(&[
            (3.0, 6.5),
            (9.5, 6.5),
            (11.5, 8.5),
            (21.0, 8.5),
            (21.0, 19.0),
            (3.0, 19.0),
        ]),
        Icon::Image => {
            g.rect(3.0, 4.0, 21.0, 20.0, 2.5);
            g.circle(9.0, 9.5, 1.8);
            g.line(&[(21.0, 15.5), (16.0, 10.5), (5.0, 20.0)]);
        }
        Icon::Audio => {
            for (x, half) in [
                (4.0, 2.0),
                (8.0, 6.0),
                (12.0, 9.0),
                (16.0, 4.5),
                (20.0, 2.5),
            ] {
                g.line(&[(x, 12.0 - half), (x, 12.0 + half)]);
            }
        }
        Icon::Mesh => {
            g.closed(&[
                (12.0, 2.5),
                (20.5, 7.2),
                (20.5, 16.8),
                (12.0, 21.5),
                (3.5, 16.8),
                (3.5, 7.2),
            ]);
            g.line(&[(3.5, 7.2), (12.0, 12.0), (20.5, 7.2)]);
            g.line(&[(12.0, 12.0), (12.0, 21.5)]);
        }
        Icon::Data => {
            g.line(&[
                (9.0, 3.5),
                (7.5, 3.5),
                (6.0, 5.0),
                (6.0, 10.0),
                (4.0, 12.0),
                (6.0, 14.0),
                (6.0, 19.0),
                (7.5, 20.5),
                (9.0, 20.5),
            ]);
            g.line(&[
                (15.0, 3.5),
                (16.5, 3.5),
                (18.0, 5.0),
                (18.0, 10.0),
                (20.0, 12.0),
                (18.0, 14.0),
                (18.0, 19.0),
                (16.5, 20.5),
                (15.0, 20.5),
            ]);
        }
        Icon::Terminal => {
            g.rect(2.5, 4.0, 21.5, 20.0, 2.5);
            g.line(&[(6.5, 9.0), (9.5, 12.0), (6.5, 15.0)]);
            g.line(&[(12.0, 15.0), (17.0, 15.0)]);
        }
        Icon::Contrast => {
            g.circle(12.0, 12.0, 9.0);
            g.fill(&g.arc(12.0, 12.0, 6.0, -PI * 0.5, PI * 0.5));
        }
        Icon::Cursor => g.closed(&[(5.0, 4.0), (19.0, 11.0), (12.5, 13.0), (10.0, 19.5)]),
        Icon::Move => {
            g.line(&[(12.0, 3.0), (12.0, 21.0)]);
            g.line(&[(3.0, 12.0), (21.0, 12.0)]);
            g.line(&[(9.5, 5.5), (12.0, 3.0), (14.5, 5.5)]);
            g.line(&[(9.5, 18.5), (12.0, 21.0), (14.5, 18.5)]);
            g.line(&[(5.5, 9.5), (3.0, 12.0), (5.5, 14.5)]);
            g.line(&[(18.5, 9.5), (21.0, 12.0), (18.5, 14.5)]);
        }
        Icon::Scale => {
            g.line(&[(14.0, 3.5), (20.5, 3.5), (20.5, 10.0)]);
            g.line(&[(10.0, 20.5), (3.5, 20.5), (3.5, 14.0)]);
            g.line(&[(20.5, 3.5), (13.5, 10.5)]);
            g.line(&[(3.5, 20.5), (10.5, 13.5)]);
        }
        Icon::Send => {
            g.line(&[(12.0, 19.0), (12.0, 5.5)]);
            g.line(&[(6.5, 11.0), (12.0, 5.5), (17.5, 11.0)]);
        }
        Icon::Info => {
            g.circle(12.0, 12.0, 9.0);
            g.line(&[(12.0, 11.0), (12.0, 16.5)]);
            g.dot(12.0, 7.8, 1.1);
        }
        Icon::Layers => {
            g.closed(&[(12.0, 3.0), (21.0, 7.5), (12.0, 12.0), (3.0, 7.5)]);
            g.line(&[(3.0, 12.0), (12.0, 16.5), (21.0, 12.0)]);
            g.line(&[(3.0, 16.5), (12.0, 21.0), (21.0, 16.5)]);
        }
        Icon::Build => {
            g.line(&[(14.5, 6.0), (18.0, 9.5)]);
            g.closed(&[(13.0, 4.5), (16.5, 1.0), (23.0, 7.5), (19.5, 11.0)]);
            g.line(&[(16.0, 8.0), (4.5, 19.5)]);
            g.line(&[(3.0, 18.0), (6.0, 21.0)]);
        }
        Icon::People => {
            g.circle(9.0, 8.0, 3.5);
            let shoulders = g.arc(9.0, 20.0, 6.0, PI, TAU);
            g.line(&shoulders);
            g.line(&g.arc(16.0, 8.0, 3.5, -PI * 0.5, PI * 0.5));
            g.line(&g.arc(16.0, 20.0, 6.0, PI * 1.5, TAU));
        }
        Icon::Review => {
            let top = g.arc(12.0, 18.0, 11.0, PI * 1.18, PI * 1.82);
            let bottom = g.arc(12.0, 6.0, 11.0, PI * 0.18, PI * 0.82);
            g.line(&top);
            g.line(&bottom);
            g.circle(12.0, 12.0, 3.0);
        }
        Icon::Book => {
            g.line(&[(12.0, 6.0), (12.0, 20.0)]);
            g.closed(&[
                (12.0, 6.0),
                (7.0, 4.5),
                (3.0, 5.0),
                (3.0, 19.0),
                (7.0, 18.5),
                (12.0, 20.0),
            ]);
            g.closed(&[
                (12.0, 6.0),
                (17.0, 4.5),
                (21.0, 5.0),
                (21.0, 19.0),
                (17.0, 18.5),
                (12.0, 20.0),
            ]);
        }
        Icon::Chart => {
            g.line(&[(3.5, 20.5), (20.5, 20.5)]);
            g.line(&[(6.5, 20.5), (6.5, 13.0)]);
            g.line(&[(11.0, 20.5), (11.0, 8.0)]);
            g.line(&[(15.5, 20.5), (15.5, 11.0)]);
            g.line(&[(20.0, 20.5), (20.0, 5.0)]);
        }
        Icon::Signal => {
            g.circle(12.0, 12.0, 1.8);
            g.line(&g.arc(12.0, 12.0, 5.5, -PI * 0.3, PI * 0.3));
            g.line(&g.arc(12.0, 12.0, 5.5, PI * 0.7, PI * 1.3));
            g.line(&g.arc(12.0, 12.0, 9.5, -PI * 0.3, PI * 0.3));
            g.line(&g.arc(12.0, 12.0, 9.5, PI * 0.7, PI * 1.3));
        }
        Icon::Lock => {
            g.rect(5.0, 11.0, 19.0, 21.0, 2.0);
            g.line(&g.arc(12.0, 9.0, 4.0, PI, TAU));
            g.line(&[(8.0, 9.0), (8.0, 11.0)]);
            g.line(&[(16.0, 9.0), (16.0, 11.0)]);
        }
        Icon::Pause => {
            g.line(&[(9.0, 5.0), (9.0, 19.0)]);
            g.line(&[(15.0, 5.0), (15.0, 19.0)]);
        }
        Icon::Stop => g.rect(6.0, 6.0, 18.0, 18.0, 2.0),
        Icon::Map => {
            g.closed(&[
                (3.0, 6.0),
                (9.0, 4.0),
                (15.0, 6.0),
                (21.0, 4.0),
                (21.0, 18.0),
                (15.0, 20.0),
                (9.0, 18.0),
                (3.0, 20.0),
            ]);
            g.line(&[(9.0, 4.0), (9.0, 18.0)]);
            g.line(&[(15.0, 6.0), (15.0, 20.0)]);
        }
        Icon::Flag => {
            g.line(&[(5.0, 21.0), (5.0, 3.5)]);
            g.closed(&[
                (5.0, 4.0),
                (19.0, 4.0),
                (15.5, 8.5),
                (19.0, 13.0),
                (5.0, 13.0),
            ]);
        }
    }
}

fn sparkle(g: &Grid<'_>, x: f32, y: f32, r: f32) {
    let k = r * 0.22;
    g.closed(&[
        (x, y - r),
        (x + k, y - k),
        (x + r, y),
        (x + k, y + k),
        (x, y + r),
        (x - k, y + k),
        (x - r, y),
        (x - k, y - k),
    ]);
}

/// The Eucalyptus mark: a gum leaf with its midrib.
fn leaf(g: &Grid<'_>, color: Color32) {
    let tip = (20.0, 4.0);
    let stem = (5.0, 19.0);
    let side = |bulge: (f32, f32)| -> Vec<(f32, f32)> {
        (0..=16)
            .map(|i| {
                let t = i as f32 / 16.0;
                let u = 1.0 - t;
                (
                    u * u * stem.0 + 2.0 * u * t * bulge.0 + t * t * tip.0,
                    u * u * stem.1 + 2.0 * u * t * bulge.1 + t * t * tip.1,
                )
            })
            .collect()
    };
    let mut outline = side((4.0, 5.0));
    outline.extend(side((19.0, 20.0)).into_iter().rev().skip(1));
    let points: Vec<Pos2> = outline.iter().map(|&(x, y)| g.p(x, y)).collect();
    g.painter.add(PathShape {
        points,
        closed: true,
        fill: color,
        stroke: PathStroke::NONE,
    });
    let rib = Stroke::new(g.stroke.width * 0.8, Color32::from_black_alpha(90));
    g.painter
        .line_segment([g.p(stem.0 + 1.5, stem.1 - 1.5), g.p(16.0, 8.0)], rib);
    g.painter
        .line_segment([g.p(2.5, 21.5), g.p(stem.0 + 1.5, stem.1 - 1.5)], g.stroke);
}
