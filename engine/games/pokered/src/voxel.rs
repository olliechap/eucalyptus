//! The voxel view: the overworld in 3D, as the 2D view's pixel art extruded into voxels
//! (`euc_voxel`), under a sun and sky, with a tilted camera that follows the player. Text
//! boxes and menus stay on the pixel canvas, drawn over the world; the title, battles and
//! full-screen menus stay 2D. It reads the same session as the 2D view and changes nothing in
//! it.
//!
//! Each map is built once when the player enters it and kept for a few maps: one mesh for the
//! map, its connected neighbours and the border around them, coloured by one texture of the
//! area in the map's palette. Heights come from each cell's foot tile: water sunk, paths and
//! floors flat, tall grass raised, ledges low, and everything the player cannot walk through
//! raised (trees and fences with relief from their pixels' shades). A building, found by
//! growing out from its door, is a box with its front wall standing. People and the player are
//! sprite frames extruded a few voxels deep, swapped per walking frame.

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use euc_asset_pipeline::Pixels;
use euc_client::{Camera, Client, WorldFeatures};
use euc_gameplay::grid::GridMover;
use euc_lighting::LightDesc;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_post::{ExposureMode, Tonemapper};
use euc_renderer::{InstanceDesc, InstanceId, MaterialId, FLAG_CAST_SHADOW, FLAG_HIDDEN};
use euc_voxel::{
    append, heightfield_mesh, oblique_box, pixel_instance, pixel_material, FigureParams,
    HeightField, ObliqueBox, PixelImage, SpriteFrames, UvMap, VoxelGeometry, VoxelParams,
};

use crate::data::{GameData, Map, Tileset};
use crate::gfx::{recolour, shade, Palette};
use crate::overworld::{neighbour_origin, sprite_frame, Overworld, CELL};
use crate::pack::{flags, paths};
use crate::session::Session;

/// Metres across one pixel: a 16-pixel cell is a metre.
pub const VOXEL: f32 = 1.0 / 16.0;
/// Blocks of border and neighbours built around a map on each side: the camera sees about
/// three and a half blocks past the player.
const MARGIN_BLOCKS: i32 = 6;
/// Maps kept built.
const KEEP_MAPS: usize = 4;
/// Heights in voxels by what a cell is.
const WATER_H: u16 = 1;
const GROUND_H: u16 = 2;
const LEDGE_H: u16 = 5;
const GRASS_H: u16 = 7;
const BLOCKED_H: u16 = 12;
/// A sprite figure's depth in voxels, and how far it leans back to face the camera.
const FIGURE_DEPTH: u16 = 3;
const FIGURE_LEAN_DEG: f32 = 30.0;
/// The fixed exposure, in EV100.
const EXPOSURE_EV: f32 = 15.0;
/// The camera: how far behind and above the player, its tilt and field of view.
const CAMERA_DISTANCE: f32 = 12.0;
const CAMERA_PITCH_DEG: f32 = 50.0;
const CAMERA_FOV_DEG: f32 = 38.0;
/// How quickly the camera catches up, per second.
const CAMERA_FOLLOW: f32 = 8.0;

/// One map's built area.
struct Area {
    map: String,
    palette: Palette,
    geometry: VoxelGeometry,
    instance: InstanceId,
}

/// A sprite sheet's figures in one palette.
struct Sheet {
    frames: SpriteFrames,
    material: MaterialId,
    height: u32,
}

/// What a map build cost, for the README and checks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuildStats {
    pub map: String,
    /// Buildings stood up as boxes.
    pub buildings: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub texture: (u32, u32),
    pub millis: f32,
}

/// The 3D view's state on the GPU and its camera.
pub struct VoxelView {
    ready: bool,
    areas: Vec<Area>,
    /// Material instances by map, made once and reused when the map comes back.
    area_materials: HashMap<String, MaterialId>,
    sheets: HashMap<(String, Palette), Sheet>,
    figures: Vec<InstanceId>,
    images: HashMap<String, (u32, u32, Vec<u8>)>,
    /// Where the camera looks, eased towards the player.
    focus: Option<Vec3>,
    /// The last map built, for checks.
    pub last_build: Option<BuildStats>,
    /// Maps built so far.
    pub builds: usize,
}

impl Default for VoxelView {
    fn default() -> Self {
        Self::new()
    }
}

impl VoxelView {
    pub fn new() -> Self {
        Self {
            ready: false,
            areas: Vec::new(),
            area_materials: HashMap::new(),
            sheets: HashMap::new(),
            figures: Vec::new(),
            images: HashMap::new(),
            focus: None,
            last_build: None,
            builds: 0,
        }
    }

    /// The pixel material and the daylight, the first time the view draws.
    fn set_up(&mut self, world: &WorldFeatures) -> Result<(), String> {
        if self.ready {
            return Ok(());
        }
        {
            let mut runtime = world.materials.lock().map_err(|e| e.to_string())?;
            if let Err(e) = runtime.add_material(pixel_material()) {
                if !matches!(e, euc_materials::MaterialError::Duplicate(_)) {
                    return Err(e.to_string());
                }
            }
        }
        // Mid-morning sun from the south-east, so fronts facing the camera are lit and
        // shadows fall up and to the left, as the art's shading suggests.
        let (e, a) = (50f32.to_radians(), 150f32.to_radians());
        let to_sun = Vec3::new(e.cos() * a.sin(), e.sin(), -e.cos() * a.cos());
        world.lighting.set_light(
            1,
            LightDesc::directional(to_sun * -1.0, 90_000.0).with_color([1.0, 0.97, 0.92]),
        );
        // A fixed exposure and the neutral tonemapper keep the palette's colours: sunlit
        // ground shows near the art's own colours, shade a step darker.
        world.post.update(|stack| {
            stack.exposure.mode = ExposureMode::Manual { ev100: EXPOSURE_EV };
            stack.bloom.enabled = false;
            stack.grade.tonemapper = Tonemapper::Neutral;
            stack.grade.saturation = 1.15;
        });
        world.post.reset_history();
        self.ready = true;
        Ok(())
    }

    /// Hides everything the view put in the scene, for the 2D view.
    pub fn hide(&mut self, client: &mut Client) {
        let scene = client.renderer.scene_mut();
        for area in &self.areas {
            let _ = scene.set_flags(area.instance, FLAG_HIDDEN);
        }
        for &f in &self.figures {
            let _ = scene.set_flags(f, FLAG_HIDDEN);
        }
        self.focus = None;
    }

    /// Draws the session in 3D, with the canvas over it, when it shows the overworld; draws
    /// the canvas alone otherwise. `dt` eases the camera; `None` puts it on the player.
    pub fn draw(
        &mut self,
        client: &mut Client,
        session: &mut Session,
        textures: &mut crate::gfx::Textures,
        dt: Option<f32>,
        capture: Option<&Path>,
    ) -> Result<(), String> {
        let mut frame = euc_renderer::CanvasFrame::new(crate::gfx::SCREEN_W, crate::gfx::SCREEN_H);
        session.draw_overlay(&mut frame, textures)?;
        textures.canvas().submit(frame);
        if !session.shows_world() {
            self.hide(client);
            return client.render_2d(capture);
        }
        let world = client.features.world()?.clone();
        self.set_up(&world)?;
        let palette = session.palette();
        let Some(w) = &session.world else {
            return client.render_2d(capture);
        };
        self.show_area(client, &world, &session.data, w, palette)?;
        self.place_figures(client, &world, &session.data, w, palette)?;
        let camera = self.camera(w, dt);
        client.render(&camera, capture)
    }

    /// Builds the area around the player's map if it is not built, and shows only it.
    fn show_area(
        &mut self,
        client: &mut Client,
        world: &WorldFeatures,
        data: &GameData,
        w: &Overworld,
        palette: Palette,
    ) -> Result<(), String> {
        let name = w.map_name().to_string();
        let found = self
            .areas
            .iter()
            .position(|a| a.map == name && a.palette == palette);
        let index = match found {
            Some(i) => i,
            None => {
                let area = self.build_area(client, world, data, w, palette)?;
                // A map built again in another palette replaces its old build.
                if let Some(old) = self.areas.iter().position(|a| a.map == name) {
                    let old = self.areas.remove(old);
                    remove_area(client, old);
                }
                if self.areas.len() >= KEEP_MAPS {
                    let old = self.areas.remove(0);
                    remove_area(client, old);
                }
                self.areas.push(area);
                self.areas.len() - 1
            }
        };
        let scene = client.renderer.scene_mut();
        for (i, area) in self.areas.iter().enumerate() {
            let flags = if i == index {
                FLAG_CAST_SHADOW
            } else {
                FLAG_HIDDEN
            };
            scene
                .set_flags(area.instance, flags)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn image(&mut self, data: &GameData, path: &str) -> Result<&(u32, u32, Vec<u8>), String> {
        if !self.images.contains_key(path) {
            let img = data
                .content
                .texture(path)
                .map_err(|e| format!("{path}: {e}"))?;
            let rgba = match img.pixels {
                Pixels::Rgba8(px) => px,
                Pixels::RgbaF32(_) => return Err(format!("{path}: expected an 8-bit image")),
            };
            self.images
                .insert(path.to_string(), (img.width, img.height, rgba));
        }
        Ok(&self.images[path])
    }

    /// One map's area: its tiles, its neighbours' and the border's as one image, heights by
    /// cell, boxes for buildings, uploaded as one mesh and one texture.
    fn build_area(
        &mut self,
        client: &mut Client,
        world: &WorldFeatures,
        data: &GameData,
        w: &Overworld,
        palette: Palette,
    ) -> Result<Area, String> {
        let started = Instant::now();
        let layout = AreaLayout::new(data, &w.map, &w.tileset);
        let (cols, rows) = (layout.cols, layout.rows);
        // The area's pixels in the pack's greys, tile by tile.
        let (img_w, img_h) = (cols as u32 * 8, rows as u32 * 8);
        let mut grey = vec![0u8; img_w as usize * img_h as usize * 4];
        for ty in 0..rows {
            for tx in 0..cols {
                let Some((tile, set)) = layout.tile(tx, ty) else {
                    continue;
                };
                let Some([sx, sy, _, _]) = set.set.source_rect(tile) else {
                    continue;
                };
                let (iw, _, src) = self.image(data, &set.set.image)?;
                let iw = *iw as usize;
                for dy in 0..8usize {
                    let from = ((sy as usize + dy) * iw + sx as usize) * 4;
                    let to = ((ty as usize * 8 + dy) * img_w as usize + tx as usize * 8) * 4;
                    if from + 32 <= src.len() {
                        grey[to..to + 32].copy_from_slice(&src[from..from + 32]);
                    }
                }
            }
        }
        // Heights by cell, then relief and buildings by pixel.
        let (ccols, crows) = (cols / 2, rows / 2);
        let class: Vec<Class> = (0..crows)
            .flat_map(|cy| (0..ccols).map(move |cx| (cx, cy)))
            .map(|(cx, cy)| layout.class(data, cx, cy))
            .collect();
        let at = |cx: i32, cy: i32| -> Class {
            if cx < 0 || cy < 0 || cx >= ccols || cy >= crows {
                return Class::Blocked;
            }
            class[(cy * ccols + cx) as usize]
        };
        let buildings = find_buildings(ccols, crows, &at);
        let mut in_building = vec![false; class.len()];
        for b in &buildings {
            for cy in b[1]..b[1] + b[3] {
                for cx in b[0]..b[0] + b[2] {
                    in_building[(cy * ccols + cx) as usize] = true;
                }
            }
        }
        let field = HeightField::from_fn(img_w, img_h, |x, y| {
            let (cx, cy) = (x as i32 / CELL, y as i32 / CELL);
            let i = (cy * ccols + cx) as usize;
            if in_building[i] {
                return None;
            }
            Some(match class[i] {
                Class::Water => WATER_H,
                Class::Ground | Class::Door => GROUND_H,
                Class::Ledge => LEDGE_H,
                Class::Grass => GRASS_H,
                Class::Blocked => {
                    // The art's background shade stays near the ground, so trees, posts and
                    // signs stand up in their own outlines, with the outline a step lower.
                    let px = (y as usize * img_w as usize + x as usize) * 4;
                    match shade(&grey[px..px + 4]) {
                        0 => GROUND_H + 1,
                        3 => BLOCKED_H,
                        _ => BLOCKED_H + 2,
                    }
                }
            })
        });
        let uv = UvMap::whole(img_w, img_h);
        let params = VoxelParams {
            voxel_size: VOXEL,
            step: VOXEL,
            bottom: false,
        };
        let mut mesh = heightfield_mesh(&field, &uv, &params).map_err(|e| e.to_string())?;
        for b in &buildings {
            let rect = [
                (b[0] * CELL) as u32,
                (b[1] * CELL) as u32,
                (b[2] * CELL) as u32,
                (b[3] * CELL) as u32,
            ];
            // Houses show two floors of wall under the roof; a two-cell building one.
            let front = if b[3] >= 3 { 2 } else { 1 } * CELL as u32;
            let piece = oblique_box(
                &ObliqueBox {
                    rect,
                    front,
                    height: front as f32 * VOXEL * 1.25,
                },
                &uv,
                VOXEL,
            )
            .map_err(|e| e.to_string())?;
            append(&mut mesh, &piece);
        }
        let rgba = recolour(&grey, &palette, false);
        let texture = format!("pokered.area.{}", w.map_name());
        let geometry = euc_voxel::upload(&mut client.renderer, &mesh).map_err(|e| e.to_string())?;
        let material = {
            let mut runtime = world.materials.lock().map_err(|e| e.to_string())?;
            runtime
                .upload_texture(&texture, img_w, img_h, &rgba, true)
                .map_err(|e| e.to_string())?;
            match self.area_materials.get(w.map_name()) {
                Some(&m) => m,
                None => {
                    let m = runtime
                        .add_instance(
                            client.renderer.scene_mut(),
                            pixel_instance(texture.clone(), texture.clone(), 0.9, 0.0),
                        )
                        .map_err(|e| e.to_string())?;
                    self.area_materials.insert(w.map_name().to_string(), m);
                    m
                }
            }
        };
        let origin = at_metres(
            layout.tx0 as f32 * 8.0 * VOXEL,
            0.0,
            layout.ty0 as f32 * 8.0 * VOXEL,
        );
        let mut desc = InstanceDesc::new(geometry.geometry, origin);
        desc.material = material;
        let instance = client
            .renderer
            .scene_mut()
            .spawn(desc)
            .map_err(|e| e.to_string())?;
        self.builds += 1;
        self.last_build = Some(BuildStats {
            map: w.map_name().to_string(),
            buildings: buildings.len(),
            vertices: mesh.positions.len(),
            triangles: mesh.indices.len() / 3,
            texture: (img_w, img_h),
            millis: started.elapsed().as_secs_f32() * 1000.0,
        });
        Ok(Area {
            map: w.map_name().to_string(),
            palette,
            geometry,
            instance,
        })
    }

    /// A sheet's figures in `palette`, built the first time it is asked for.
    fn sheet(
        &mut self,
        client: &mut Client,
        world: &WorldFeatures,
        data: &GameData,
        name: &str,
        palette: Palette,
    ) -> Result<&Sheet, String> {
        let key = (name.to_string(), palette);
        if !self.sheets.contains_key(&key) {
            let path = paths::sprite(name);
            let (iw, ih, grey) = self.image(data, &path)?.clone();
            let rgba = recolour(&grey, &palette, true);
            let image = PixelImage::new(iw, ih, &rgba).map_err(|e| e.to_string())?;
            let frames = SpriteFrames::build(
                &mut client.renderer,
                &image,
                [16, 16],
                &FigureParams {
                    voxel_size: VOXEL,
                    depth: FIGURE_DEPTH,
                    flip_x: false,
                },
            )
            .map_err(|e| e.to_string())?;
            let texture = format!("pokered.sprite.{name}.{}", self.sheets.len());
            let material = {
                let mut runtime = world.materials.lock().map_err(|e| e.to_string())?;
                runtime
                    .upload_texture(&texture, iw, ih, &rgba, true)
                    .map_err(|e| e.to_string())?;
                runtime
                    .add_instance(
                        client.renderer.scene_mut(),
                        pixel_instance(texture.clone(), texture, 0.8, 0.0),
                    )
                    .map_err(|e| e.to_string())?
            };
            self.sheets.insert(
                key.clone(),
                Sheet {
                    frames,
                    material,
                    height: ih,
                },
            );
        }
        Ok(&self.sheets[&key])
    }

    /// Puts a figure on every person and the player, each frame: its walking frame, facing
    /// and place, raised by the jump.
    fn place_figures(
        &mut self,
        client: &mut Client,
        world: &WorldFeatures,
        data: &GameData,
        w: &Overworld,
        palette: Palette,
    ) -> Result<(), String> {
        let mut movers: Vec<(&GridMover, &str)> = w
            .actors
            .iter()
            .map(|a| (&a.mover, a.object.sprite.as_str()))
            .collect();
        movers.push((&w.player, "red"));
        let mut used = 0;
        for (mover, sheet_name) in movers {
            let (geometry, material) = {
                let sheet = self.sheet(client, world, data, sheet_name, palette)?;
                let (src, flip) = sprite_frame(mover, sheet.height);
                let index = src[1] / 16;
                let Some(g) = sheet
                    .frames
                    .get(index, flip)
                    .or_else(|| sheet.frames.get(0, false))
                else {
                    continue;
                };
                (g, sheet.material)
            };
            let (ox, oy) = mover.pixel_offset(CELL);
            let x = (mover.cell.0 * CELL + ox) as f32 * VOXEL + 0.5;
            let z = (mover.cell.1 * CELL + oy) as f32 * VOXEL + 0.5;
            let y = (f32::from(GROUND_H) + mover.jump_height(8) as f32) * VOXEL;
            let pos = at_metres(x, y, z);
            let lean = Quat::from_axis_angle(Vec3::X, -FIGURE_LEAN_DEG.to_radians());
            let scene = client.renderer.scene_mut();
            if let Some(&id) = self.figures.get(used) {
                scene
                    .set_geometry(id, geometry)
                    .map_err(|e| e.to_string())?;
                scene
                    .set_material(id, material)
                    .map_err(|e| e.to_string())?;
                scene
                    .set_transform(id, pos, lean, Vec3::ONE)
                    .map_err(|e| e.to_string())?;
                scene
                    .set_flags(id, FLAG_CAST_SHADOW)
                    .map_err(|e| e.to_string())?;
            } else {
                let mut desc = InstanceDesc::new(geometry, pos);
                desc.material = material;
                desc.rotation = lean;
                let id = scene.spawn(desc).map_err(|e| e.to_string())?;
                self.figures.push(id);
            }
            used += 1;
        }
        let scene = client.renderer.scene_mut();
        for &id in &self.figures[used..] {
            let _ = scene.set_flags(id, FLAG_HIDDEN);
        }
        Ok(())
    }

    /// Above and behind the player, tilted down, easing after them.
    fn camera(&mut self, w: &Overworld, dt: Option<f32>) -> Camera {
        let (ox, oy) = w.player.pixel_offset(CELL);
        let target = Vec3::new(
            (w.player.cell.0 * CELL + ox) as f32 * VOXEL + 0.5,
            f32::from(GROUND_H) * VOXEL + 0.5,
            (w.player.cell.1 * CELL + oy) as f32 * VOXEL + 0.5,
        );
        let focus = match (self.focus, dt) {
            (Some(f), Some(dt)) => {
                let k = 1.0 - (-CAMERA_FOLLOW * dt).exp();
                f + (target - f) * k
            }
            _ => target,
        };
        self.focus = Some(focus);
        let pitch = CAMERA_PITCH_DEG.to_radians();
        let eye = focus
            + Vec3::new(
                0.0,
                CAMERA_DISTANCE * pitch.sin(),
                CAMERA_DISTANCE * pitch.cos(),
            );
        Camera::looking_at(
            at_metres(eye.x, eye.y, eye.z),
            at_metres(focus.x, focus.y, focus.z),
            CAMERA_FOV_DEG.to_radians(),
        )
    }
}

fn remove_area(client: &mut Client, area: Area) {
    client.renderer.scene_mut().despawn(area.instance);
    area.geometry.remove(&mut client.renderer);
}

fn at_metres(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

/// What a cell is, for its height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Water,
    Ground,
    /// Walkable, and a building's door.
    Door,
    Ledge,
    Grass,
    Blocked,
}

/// The tiles around a map: the map, its neighbours and the border, as the 2D view draws them,
/// in a rectangle `MARGIN_BLOCKS` wider on every side.
struct AreaLayout<'a> {
    map: &'a Map,
    tileset: &'a Tileset,
    neighbours: Vec<(std::rc::Rc<Map>, std::rc::Rc<Tileset>, (i32, i32))>,
    border: Option<euc_tilemap::TilePattern>,
    /// The area's top-left tile in the map's tiles, and its size in tiles.
    tx0: i32,
    ty0: i32,
    cols: i32,
    rows: i32,
}

impl<'a> AreaLayout<'a> {
    fn new(data: &GameData, map: &'a Map, tileset: &'a Tileset) -> Self {
        let neighbours = map
            .data
            .connections
            .iter()
            .filter_map(|c| {
                let n = data.map(&c.map).ok()?;
                let t = data.tileset(&n.data.tileset).ok()?;
                let origin = neighbour_origin(map, &n, c);
                Some((n, t, origin))
            })
            .collect();
        let margin = MARGIN_BLOCKS * 4;
        Self {
            map,
            tileset,
            neighbours,
            border: tileset.rules.blocks.pattern(map.data.border_block),
            tx0: -margin,
            ty0: -margin,
            cols: map.tiles.width as i32 + margin * 2,
            rows: map.tiles.height as i32 + margin * 2,
        }
    }

    /// The tile at area tile `tx`, `ty`, and its tileset.
    fn tile(&self, tx: i32, ty: i32) -> Option<(u16, &Tileset)> {
        let (mx, my) = (tx + self.tx0, ty + self.ty0);
        if let Some(t) = self.map.tiles.get(mx, my) {
            return Some((t, self.tileset));
        }
        for (n, set, origin) in &self.neighbours {
            if let Some(t) = n.tiles.get(mx - origin.0 * 2, my - origin.1 * 2) {
                return Some((t, set));
            }
        }
        Some((self.border.as_ref()?.get(mx, my)?, self.tileset))
    }

    /// What area cell `cx`, `cy` is, from its foot tile.
    fn class(&self, data: &GameData, cx: i32, cy: i32) -> Class {
        let Some((tile, set)) = self.tile(cx * 2, cy * 2 + 1) else {
            return Class::Blocked;
        };
        let f = &set.set;
        if f.has(tile, flags::WATER) {
            Class::Water
        } else if f.has(tile, flags::GRASS) {
            Class::Grass
        } else if f.has(tile, flags::DOOR) {
            Class::Door
        } else if f.has(tile, flags::PASSABLE) {
            Class::Ground
        } else if set.rules.name == "overworld" && data.ledges.iter().any(|r| r.ledge == tile) {
            Class::Ledge
        } else {
            Class::Blocked
        }
    }
}

/// Buildings as rectangles of cells (x, y, width, height): from each door, out along its row
/// over the blocked wall either side, then up over blocked cells while the whole row is, at
/// most five cells tall. A door is a cell whose foot tile is a door and that has a blocked
/// cell on each side.
fn find_buildings(cols: i32, rows: i32, at: &impl Fn(i32, i32) -> Class) -> Vec<[i32; 4]> {
    const WIDEST: i32 = 8;
    const TALLEST: i32 = 5;
    let blocked = |x: i32, y: i32| at(x, y) == Class::Blocked;
    let mut out: Vec<[i32; 4]> = Vec::new();
    for cy in 0..rows {
        for cx in 0..cols {
            if at(cx, cy) != Class::Door || !blocked(cx - 1, cy) || !blocked(cx + 1, cy) {
                continue;
            }
            let (mut left, mut right) = (cx, cx);
            while left > 0 && blocked(left - 1, cy) && right - left + 1 < WIDEST {
                left -= 1;
            }
            while right + 1 < cols && blocked(right + 1, cy) && right - left + 1 < WIDEST {
                right += 1;
            }
            // How tall the blocked run above each column of the row is, then the span round
            // the door with the largest rectangle.
            let tall: Vec<i32> = (left..=right)
                .map(|x| {
                    let mut h = 1;
                    while h < TALLEST && cy - h >= 0 && blocked(x, cy - h) {
                        h += 1;
                    }
                    h
                })
                .collect();
            let mut best = (0, cx, cx, 1);
            for l in left..=cx {
                for r in cx..=right {
                    let h = tall[(l - left) as usize..=(r - left) as usize]
                        .iter()
                        .copied()
                        .min()
                        .unwrap_or(1);
                    let area = (r - l + 1) * h;
                    if area > best.0 {
                        best = (area, l, r, h);
                    }
                }
            }
            let (_, left, right, h) = best;
            let rect = [left, cy - h + 1, right - left + 1, h];
            let overlaps = out.iter().any(|o| {
                rect[0] < o[0] + o[2]
                    && o[0] < rect[0] + rect[2]
                    && rect[1] < o[1] + o[3]
                    && o[1] < rect[1] + rect[3]
            });
            if rect[3] >= 2 && !overlaps {
                out.push(rect);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_building_grows_from_its_door_over_its_walls() {
        // A 4x3 house with its door in the bottom row, a tree beside it, open ground round.
        let map = [
            "......", //
            ".####.", //
            ".####.", //
            ".#D##T", //
            "......",
        ];
        let at = |x: i32, y: i32| -> Class {
            let Some(row) = map.get(y as usize) else {
                return Class::Ground;
            };
            match row.as_bytes().get(x as usize) {
                Some(b'#') | Some(b'T') => Class::Blocked,
                Some(b'D') => Class::Door,
                _ => Class::Ground,
            }
        };
        // The row runs on over the tree, but the largest rectangle round the door is the
        // house.
        assert_eq!(find_buildings(6, 5, &at), vec![[1, 1, 4, 3]]);
        // A door with no wall either side is not a building's.
        let open = |x: i32, y: i32| {
            if y == 3 && x == 1 {
                Class::Ground
            } else {
                at(x, y)
            }
        };
        assert!(find_buildings(6, 5, &open).is_empty());
    }
}
