//! Object layers (TILE-02): points, rectangles and polygons placed on a map, each with an id,
//! a name, the game's kind and properties. They mark what tiles cannot: where things start,
//! areas that trigger something, paths' corners, and wall outlines that do not follow the
//! grid. The engine never reads a kind or a property; they are the game's.
//!
//! Objects are in the map's pixel space, like tiles: x right, y down, from the ground layer's
//! top-left corner. As in Tiled, an object's `(x, y)` is its anchor, a rectangle extends right
//! and down from it, a polygon's points are offsets from it, and `rotation` (radians from +x
//! toward +y, so clockwise on screen) turns the object about it. Objects marked `solid` become
//! blockers in a [`CollisionWorld`] through [`TileMap::add_solids`](crate::TileMap::add_solids):
//! a rectangle as one oriented box, a polygon as its convex pieces, an ellipse as a 16-sided
//! polygon. Ellipses, polylines and tile objects (TILE-03) carry what Tiled and LDtk maps hold.

use std::collections::BTreeMap;

use euc_math::Vec2;
use serde::{Deserialize, Serialize};

use crate::polygon::{checked, polygon_holds};
use crate::{
    is_false, Blocker, BlockerId, CollisionWorld, ConvexBlocker, TileId, TilemapError,
    MAX_POLYGON_POINTS,
};

/// An object's id, unique across its map. Ids are the map's to give; Tiled starts at 1.
pub type ObjectId = u32;

/// An object's shape, relative to its anchor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ObjectShape {
    /// A place with no area: a start point, a path's corner.
    Point,
    /// A rectangle extending `width` right and `height` down from the anchor, before rotation.
    Rect { width: f32, height: f32 },
    /// A simple polygon (its edges do not cross or touch), points as offsets from the anchor,
    /// in either winding.
    Polygon { points: Vec<(f32, f32)> },
    /// The ellipse inside a `width` by `height` box extending right and down from the anchor.
    /// Solid, it blocks as the 16-sided polygon inside it.
    Ellipse { width: f32, height: f32 },
    /// An open path of at least 2 points, as offsets from the anchor: a patrol route, a rail.
    /// It holds no point and cannot be solid.
    Polyline { points: Vec<(f32, f32)> },
    /// A tile of the map's tile set `set` drawn as an object, stretched over a `width` by
    /// `height` box extending right and down from the anchor (the anchor is the box's top-left
    /// corner, as for a rectangle), with flips as a layer's tiles have them. It holds points and
    /// blocks as its box.
    Tile {
        set: u16,
        tile: TileId,
        #[serde(default)]
        flip: u8,
        width: f32,
        height: f32,
    },
}

/// cos and sin of k × 22.5°, for the ellipse's 16 points.
const SIXTEENTHS: [(f32, f32); 16] = [
    (1.0, 0.0),
    (0.923_879_5, 0.382_683_43),
    (
        std::f32::consts::FRAC_1_SQRT_2,
        std::f32::consts::FRAC_1_SQRT_2,
    ),
    (0.382_683_43, 0.923_879_5),
    (0.0, 1.0),
    (-0.382_683_43, 0.923_879_5),
    (
        -std::f32::consts::FRAC_1_SQRT_2,
        std::f32::consts::FRAC_1_SQRT_2,
    ),
    (-0.923_879_5, 0.382_683_43),
    (-1.0, 0.0),
    (-0.923_879_5, -0.382_683_43),
    (
        -std::f32::consts::FRAC_1_SQRT_2,
        -std::f32::consts::FRAC_1_SQRT_2,
    ),
    (-0.382_683_43, -0.923_879_5),
    (0.0, -1.0),
    (0.382_683_43, -0.923_879_5),
    (
        std::f32::consts::FRAC_1_SQRT_2,
        -std::f32::consts::FRAC_1_SQRT_2,
    ),
    (0.923_879_5, -0.382_683_43),
];

/// A property's value. The game names the keys and reads the values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PropertyValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    /// Another object of the same map, such as where a door leads.
    Object(ObjectId),
}

/// One object on a map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapObject {
    pub id: ObjectId,
    #[serde(default)]
    pub name: String,
    /// What the object is, in the game's words. The engine never reads it.
    #[serde(default)]
    pub kind: String,
    /// The anchor, in map pixels.
    pub x: f32,
    pub y: f32,
    /// Radians from +x toward +y about the anchor.
    #[serde(default)]
    pub rotation: f32,
    pub shape: ObjectShape,
    /// Bodies cannot enter it: [`TileMap::add_solids`](crate::TileMap::add_solids) makes it
    /// blockers. Points cannot be solid.
    #[serde(default)]
    pub solid: bool,
    /// When solid, rays and sight stop at it too; false for a solid that can be seen through.
    #[serde(default = "yes")]
    pub blocks_rays: bool,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
}

fn yes() -> bool {
    true
}

fn refuse<T>(id: ObjectId, message: impl Into<String>) -> Result<T, TilemapError> {
    Err(TilemapError::Object(format!(
        "object {id}: {}",
        message.into()
    )))
}

impl MapObject {
    /// An object with no name, rotation or properties, not solid.
    pub fn new(id: ObjectId, kind: impl Into<String>, x: f32, y: f32, shape: ObjectShape) -> Self {
        Self {
            id,
            name: String::new(),
            kind: kind.into(),
            x,
            y,
            rotation: 0.0,
            shape,
            solid: false,
            blocks_rays: true,
            properties: BTreeMap::new(),
        }
    }

    /// Checks the numbers are finite, a rectangle's size is not negative (and not zero when
    /// solid), a polygon is simple with non-zero area, and a point is not solid.
    pub fn validate(&self) -> Result<(), TilemapError> {
        if ![self.x, self.y, self.rotation]
            .iter()
            .all(|v| v.is_finite())
        {
            return refuse(self.id, "position or rotation is not finite");
        }
        match &self.shape {
            ObjectShape::Point => {
                if self.solid {
                    return refuse(self.id, "a point cannot be solid");
                }
            }
            ObjectShape::Rect { width, height }
            | ObjectShape::Ellipse { width, height }
            | ObjectShape::Tile { width, height, .. } => {
                if !(width.is_finite() && height.is_finite() && *width >= 0.0 && *height >= 0.0) {
                    return refuse(self.id, format!("box size {width} x {height}"));
                }
                if self.solid && (*width == 0.0 || *height == 0.0) {
                    return refuse(self.id, "a solid box or ellipse needs an area");
                }
                if let ObjectShape::Tile { flip, .. } = &self.shape {
                    if *flip > 7 {
                        return refuse(self.id, format!("flip value {flip} is not 0 to 7"));
                    }
                }
            }
            ObjectShape::Polygon { points } => {
                checked(&to_vec2(points))
                    .map_err(|e| TilemapError::Object(format!("object {}: {e}", self.id)))?;
            }
            ObjectShape::Polyline { points } => {
                if self.solid {
                    return refuse(self.id, "a polyline cannot be solid");
                }
                if points.len() < 2 || points.len() > MAX_POLYGON_POINTS {
                    return refuse(
                        self.id,
                        format!(
                            "a polyline needs 2 to {MAX_POLYGON_POINTS} points, not {}",
                            points.len()
                        ),
                    );
                }
                if !points.iter().all(|p| p.0.is_finite() && p.1.is_finite()) {
                    return refuse(self.id, "a polyline point is not finite");
                }
            }
        }
        Ok(())
    }

    /// The (sin, cos) of the rotation; exact for no rotation.
    fn turn(&self) -> (f32, f32) {
        if self.rotation == 0.0 {
            (0.0, 1.0)
        } else {
            (
                euc_math::det::sin(self.rotation),
                euc_math::det::cos(self.rotation),
            )
        }
    }

    /// The shape's points relative to the anchor, before rotation.
    fn local_outline(&self) -> Vec<Vec2> {
        match &self.shape {
            ObjectShape::Point => vec![Vec2::ZERO],
            ObjectShape::Rect { width, height } | ObjectShape::Tile { width, height, .. } => vec![
                Vec2::ZERO,
                Vec2::new(*width, 0.0),
                Vec2::new(*width, *height),
                Vec2::new(0.0, *height),
            ],
            ObjectShape::Polygon { points } | ObjectShape::Polyline { points } => to_vec2(points),
            ObjectShape::Ellipse { width, height } => {
                let (rx, ry) = (width * 0.5, height * 0.5);
                SIXTEENTHS
                    .iter()
                    .map(|&(c, s)| Vec2::new(rx + rx * c, ry + ry * s))
                    .collect()
            }
        }
    }

    /// The outline in map pixels after rotation: the point, the four corners of a rectangle
    /// or tile from the anchor clockwise on screen, the points of a polygon or polyline, or the
    /// 16 points of the polygon inside an ellipse.
    pub fn outline(&self) -> Vec<(f32, f32)> {
        let (sin, cos) = self.turn();
        self.local_outline()
            .into_iter()
            .map(|p| {
                (
                    self.x + cos * p.x - sin * p.y,
                    self.y + sin * p.x + cos * p.y,
                )
            })
            .collect()
    }

    /// The outline's bounds: min x, min y, max x, max y.
    pub fn bounds(&self) -> [f32; 4] {
        let outline = self.outline();
        let mut b = [outline[0].0, outline[0].1, outline[0].0, outline[0].1];
        for &(x, y) in &outline[1..] {
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        b
    }

    /// Whether the object's area holds `point`, edges included. A point object holds nothing.
    pub fn contains(&self, point: (f32, f32)) -> bool {
        let (sin, cos) = self.turn();
        let (dx, dy) = (point.0 - self.x, point.1 - self.y);
        let local = Vec2::new(cos * dx + sin * dy, cos * dy - sin * dx);
        match &self.shape {
            ObjectShape::Point | ObjectShape::Polyline { .. } => false,
            ObjectShape::Rect { width, height } | ObjectShape::Tile { width, height, .. } => {
                local.x >= 0.0 && local.y >= 0.0 && local.x <= *width && local.y <= *height
            }
            ObjectShape::Polygon { points } => {
                points.len() >= 3 && polygon_holds(&to_vec2(points), local)
            }
            ObjectShape::Ellipse { width, height } => {
                let (rx, ry) = (width * 0.5, height * 0.5);
                if rx <= 0.0 || ry <= 0.0 {
                    return false;
                }
                let (u, v) = ((local.x - rx) / rx, (local.y - ry) / ry);
                u * u + v * v <= 1.0
            }
        }
    }

    pub fn property(&self, key: &str) -> Option<&PropertyValue> {
        self.properties.get(key)
    }

    /// The blockers this object becomes under `place`, or none when it is not solid.
    fn blockers(&self, place: ObjectPlacement) -> Result<Vec<Solid>, TilemapError> {
        if !self.solid {
            return Ok(Vec::new());
        }
        self.validate()?;
        let scale = place.metres_per_pixel;
        let at = |p: (f32, f32)| place.offset + Vec2::new(p.0, p.1) * scale;
        match &self.shape {
            ObjectShape::Point | ObjectShape::Polyline { .. } => Ok(Vec::new()),
            ObjectShape::Rect { width, height } | ObjectShape::Tile { width, height, .. } => {
                let (sin, cos) = self.turn();
                let (hx, hy) = (width * 0.5, height * 0.5);
                let center = (self.x + cos * hx - sin * hy, self.y + sin * hx + cos * hy);
                Ok(vec![Solid::Box(Blocker {
                    center: at(center),
                    half_extents: Vec2::new(hx, hy) * scale,
                    angle: self.rotation,
                    blocks_rays: self.blocks_rays,
                })])
            }
            ObjectShape::Polygon { .. } | ObjectShape::Ellipse { .. } => {
                let points: Vec<Vec2> = self.outline().into_iter().map(at).collect();
                crate::convex_pieces(&points)
                    .and_then(|pieces| {
                        pieces
                            .iter()
                            .map(|piece| {
                                ConvexBlocker::new(piece, self.blocks_rays).map(Solid::Convex)
                            })
                            .collect()
                    })
                    .map_err(|e| TilemapError::Object(format!("object {}: {e}", self.id)))
            }
        }
    }
}

fn to_vec2(points: &[(f32, f32)]) -> Vec<Vec2> {
    points.iter().map(|&(x, y)| Vec2::new(x, y)).collect()
}

/// A blocker an object becomes.
enum Solid {
    Box(Blocker),
    Convex(ConvexBlocker),
}

/// A named list of objects on a map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObjectLayer {
    pub name: String,
    /// Where the layer sits among the tile layers' orders, for an editor and for a game that
    /// draws its objects' sprites; the engine draws nothing of it.
    #[serde(default)]
    pub order: i16,
    #[serde(default)]
    pub objects: Vec<MapObject>,
    /// Hidden in the editor the map came from. The engine draws no objects, so this is only
    /// data for the game and tools; a hidden layer's solids still block.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// The layer's properties, as the game names them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, PropertyValue>,
}

impl ObjectLayer {
    pub fn new(name: impl Into<String>, order: i16) -> Self {
        Self {
            name: name.into(),
            order,
            objects: Vec::new(),
            hidden: false,
            properties: BTreeMap::new(),
        }
    }

    pub fn get(&self, id: ObjectId) -> Option<&MapObject> {
        self.objects.iter().find(|o| o.id == id)
    }

    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut MapObject> {
        self.objects.iter_mut().find(|o| o.id == id)
    }

    /// The objects whose area holds `point`, in layer order.
    pub fn objects_at(&self, point: (f32, f32)) -> impl Iterator<Item = &MapObject> {
        self.objects.iter().filter(move |o| o.contains(point))
    }
}

/// Where a map's pixels are in a collision world: metres = `offset` + pixels ×
/// `metres_per_pixel`. For a grid made from a tile layer with `cell_size` metres per tile,
/// `metres_per_pixel` is `cell_size / tile_width`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectPlacement {
    pub metres_per_pixel: f32,
    pub offset: Vec2,
}

impl ObjectPlacement {
    pub fn new(metres_per_pixel: f32, offset: Vec2) -> Self {
        Self {
            metres_per_pixel,
            offset,
        }
    }
}

/// The blockers solid objects became, by object id, so a game can take one object's away (a
/// door opens) or all of them (the map unloads).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectBlockers {
    by_object: BTreeMap<ObjectId, Vec<BlockerId>>,
}

impl ObjectBlockers {
    /// The blockers of object `id`; empty when it has none.
    pub fn get(&self, id: ObjectId) -> &[BlockerId] {
        self.by_object.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Every object with blockers, by id.
    pub fn iter(&self) -> impl Iterator<Item = (ObjectId, &[BlockerId])> {
        self.by_object
            .iter()
            .map(|(&id, list)| (id, list.as_slice()))
    }

    /// How many objects have blockers.
    pub fn len(&self) -> usize {
        self.by_object.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_object.is_empty()
    }

    /// Removes object `id`'s blockers from `world`; false when it has none here.
    pub fn remove_object(&mut self, world: &mut CollisionWorld, id: ObjectId) -> bool {
        match self.by_object.remove(&id) {
            Some(list) => {
                for blocker in list {
                    world.remove_blocker(blocker);
                }
                true
            }
            None => false,
        }
    }

    /// Removes every blocker listed here from `world`.
    pub fn remove_all(&mut self, world: &mut CollisionWorld) {
        for (_, list) in std::mem::take(&mut self.by_object) {
            for blocker in list {
                world.remove_blocker(blocker);
            }
        }
    }
}

/// Validates the map and the placement, makes every solid object's blockers, and only then
/// adds them, in layer and object order.
pub(crate) fn add_solids(
    layers: &[ObjectLayer],
    world: &mut CollisionWorld,
    place: ObjectPlacement,
) -> Result<ObjectBlockers, TilemapError> {
    let scale = place.metres_per_pixel;
    if !(scale.is_finite()
        && scale > 0.0
        && place.offset.x.is_finite()
        && place.offset.y.is_finite())
    {
        return Err(TilemapError::Object(format!(
            "placement {place:?}: the scale must be positive and every value finite"
        )));
    }
    let mut made = Vec::new();
    for layer in layers {
        for object in &layer.objects {
            let solids = object.blockers(place)?;
            if !solids.is_empty() {
                made.push((object.id, solids));
            }
        }
    }
    let mut out = ObjectBlockers::default();
    for (id, solids) in made {
        let list = solids
            .into_iter()
            .map(|solid| match solid {
                Solid::Box(b) => world.add_blocker(b),
                Solid::Convex(c) => world.add_convex(c),
            })
            .collect();
        out.by_object.insert(id, list);
    }
    Ok(out)
}
