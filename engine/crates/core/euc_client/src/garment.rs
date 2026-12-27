//! Garments authored in a file (CHAR-43): an artist paints where a cape is held, names it by its
//! material, and writes a `.garment.ron` beside the model. [`GarmentDef::bind`] finds it in the
//! scene as loaded and gives what [`crate::wear_garment`] takes.
//!
//! The file names joints, a mesh and a material, and never a vertex: the cook joins equal
//! vertices and numbers the rest again, so a number written down would point elsewhere. Pins are
//! found by the painted colour or the joint weights, which the cook keeps.
//!
//! Version 1; every field of `cloth` may be left out, and is then `ClothDesc::new`'s:
//!
//! ```ron
//! (
//!     version: 1,
//!     mesh: "ranger",            // may be left out when the scene has one skinned mesh
//!     material: "cape",          // the submesh with this material is the garment
//!     anchor: "spine_03",
//!     pinned: Painted(channel: Red, over: 0.5),
//!     // or: Weighted(joints: ["clavicle_l", "clavicle_r"], over: 0.9)
//!     cloth: (density: 0.4, bend_compliance: 0.3, thickness: 0.015),
//!     sheen: Some((amount: 0.5, roughness: 0.6)),
//!     body: [
//!         (joint: "spine_03", end: Joint("neck_01"), radius: 0.15),
//!         (joint: "thigh_l", end: Offset((0.0, -0.40, 0.0)), radius: 0.09),
//!     ],
//!     // The character's lighter meshes, if it has them, and the garment's material there.
//!     lods: [(mesh: "ranger_lod1", material: "cape")],
//! )
//! ```

use euc_animation::{CapsuleEnd, Pose, Skeleton};
use euc_asset_pipeline::ir::{MeshIr, SceneIr, Submesh};
use euc_char_render::{CharacterClothDesc, ClothSheen};
use euc_math::{Transform, Vec3};
use euc_physics::{
    ClothAttachment, ClothDesc, ClothMesh, ClothSim, MAX_CLOTH_COLLIDERS, MAX_CLOTH_VERTICES,
};
use serde::{Deserialize, Serialize};

use crate::{ClothBody, ClothCapsule};

/// The version of the garment format [`GarmentDef::from_ron`] reads.
pub const GARMENT_VERSION: u32 = 1;

/// A channel of a mesh's painted colours, in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaintChannel {
    Red,
    Green,
    Blue,
    Alpha,
}

/// Which vertices of a garment stay on the skeleton.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum GarmentPins {
    /// Those whose painted colour is over the value.
    Painted { channel: PaintChannel, over: f32 },
    /// Those whose weights on these joints add up to more than the value.
    Weighted { joints: Vec<String>, over: f32 },
}

/// A part of the body that holds the garment off: a capsule on a joint, as a ragdoll's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GarmentCapsule {
    pub joint: String,
    pub end: CapsuleEnd,
    /// Metres.
    pub radius: f32,
}

/// The garment in a lighter mesh of the same character (CHAR-42).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GarmentLod {
    /// The mesh's name.
    pub mesh: String,
    /// The name of the material that only the garment has there.
    pub material: String,
}

/// [`ClothDesc`]'s tunable values. One left out of the file is [`ClothDesc::new`]'s.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GarmentCloth {
    pub stretch_compliance: f32,
    pub max_stretch: f32,
    pub bend_compliance: f32,
    pub substeps: u8,
    pub density: f32,
    pub thickness: f32,
    pub friction: f32,
    pub self_collision: bool,
    pub damping: f32,
    pub air_drag: f32,
}

impl Default for GarmentCloth {
    fn default() -> Self {
        let d = ClothDesc::new(ClothMesh::default(), Vec::new());
        Self {
            stretch_compliance: d.stretch_compliance,
            max_stretch: d.max_stretch,
            bend_compliance: d.bend_compliance,
            substeps: d.substeps,
            density: d.density,
            thickness: d.thickness,
            friction: d.friction,
            self_collision: d.self_collision,
            damping: d.damping,
            air_drag: d.air_drag,
        }
    }
}

impl GarmentCloth {
    fn desc(&self, mesh: ClothMesh, attachments: Vec<ClothAttachment>) -> ClothDesc {
        ClothDesc {
            stretch_compliance: self.stretch_compliance,
            max_stretch: self.max_stretch,
            bend_compliance: self.bend_compliance,
            substeps: self.substeps,
            density: self.density,
            thickness: self.thickness,
            friction: self.friction,
            self_collision: self.self_collision,
            damping: self.damping,
            air_drag: self.air_drag,
            ..ClothDesc::new(mesh, attachments)
        }
    }

    /// Refuses what the simulation would, by making the smallest cloth of these values.
    fn check(&self) -> Result<(), GarmentError> {
        let mesh = ClothMesh {
            positions: vec![
                Vec3::ZERO,
                Vec3::new(0.1, 0.0, 0.0),
                Vec3::new(0.0, 0.1, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        };
        match ClothSim::new(&self.desc(mesh, Vec::new())) {
            Ok(_) => Ok(()),
            Err(e) => Err(GarmentError::Value(format!("cloth: {e}"))),
        }
    }
}

/// A garment as authored: a `.garment.ron` file (module docs). Unknown fields are refused.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GarmentDef {
    pub version: u32,
    /// The mesh's name; `None` when the scene has one skinned mesh.
    #[serde(default, with = "plain", skip_serializing_if = "Option::is_none")]
    pub mesh: Option<String>,
    /// The name of the material that only the garment has.
    pub material: String,
    /// The joint that carries it.
    pub anchor: String,
    pub pinned: GarmentPins,
    #[serde(default)]
    pub cloth: GarmentCloth,
    #[serde(default)]
    pub sheen: Option<ClothSheen>,
    #[serde(default)]
    pub body: Vec<GarmentCapsule>,
    /// The character's lighter meshes that the garment is drawn on too.
    #[serde(default)]
    pub lods: Vec<GarmentLod>,
}

/// A name that may be left out, written as the name alone and not as `Some(name)`.
mod plain {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(name: &Option<String>, to: S) -> Result<S::Ok, S::Error> {
        name.as_deref().unwrap_or_default().serialize(to)
    }

    pub fn deserialize<'d, D: Deserializer<'d>>(from: D) -> Result<Option<String>, D::Error> {
        String::deserialize(from).map(Some)
    }
}

/// What is wrong with a garment file, or with the model it is for, and where.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum GarmentError {
    /// It is not RON, has an unknown field, or lacks one.
    #[error("garment file: {0}")]
    Ron(String),
    #[error("garment file: version {0} (this engine reads {GARMENT_VERSION})")]
    Version(u32),
    /// A field and why its value is refused.
    #[error("garment file: {0}")]
    Value(String),
    #[error("garment: {wanted}; the skinned meshes are {names:?}")]
    Mesh { wanted: String, names: Vec<String> },
    #[error(
        "garment: {found} submeshes of mesh {mesh:?} have the material {material:?}, and it takes \
         one; the materials are {names:?}"
    )]
    Material {
        mesh: String,
        material: String,
        found: usize,
        names: Vec<String>,
    },
    /// A field that names a joint the skeleton lacks.
    #[error("garment: {field} names the joint {joint:?}, which the skeleton does not have")]
    Joint { field: String, joint: String },
    #[error("garment: its pins are painted, and mesh {mesh:?} has no painted colours")]
    NoColours { mesh: String },
    #[error(
        "garment: `pinned` picks {picked} of the {of} vertices of {material:?}; it must pick some \
         and not all"
    )]
    Pins {
        material: String,
        picked: usize,
        of: usize,
    },
    #[error(
        "garment: mesh {mesh:?}: vertex {vertex} at {position:?} is in {material:?} and in {other:?} too; \
         separate the two pieces in the modelling tool and move the garment's edge a millimetre \
         off the other"
    )]
    Shared {
        mesh: String,
        vertex: u32,
        position: [f32; 3],
        material: String,
        other: String,
    },
    #[error(
        "garment: mesh {mesh:?}: vertex {vertex} lies between the vertices of {material:?} and no triangle uses it"
    )]
    Gap {
        mesh: String,
        vertex: u32,
        material: String,
    },
    #[error("garment: mesh {mesh:?}: {material:?} has {vertices} vertices; the most is {MAX_CLOTH_VERTICES}")]
    TooLarge {
        mesh: String,
        material: String,
        vertices: usize,
    },
    /// [`GarmentDef::check`] could not prepare the mesh as the cook does.
    #[error("garment: the cook refuses its mesh: {0}")]
    Cook(String),
}

/// A garment found in its scene ([`GarmentDef::bind`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Garment {
    /// Its mesh in `SceneIr::meshes`.
    pub mesh: usize,
    /// Its submesh there, for `Characters::cloth_part`.
    pub part: u32,
    /// For [`crate::wear_garment`].
    pub desc: CharacterClothDesc,
    /// For [`crate::wear_garment`].
    pub body: ClothBody,
    /// For the part's `PartLook`.
    pub sheen: Option<ClothSheen>,
    /// Its mesh and submesh for each of [`GarmentDef::lods`], for
    /// `Characters::cloth_part_with_lods`.
    pub lods: Vec<(usize, u32)>,
}

impl GarmentDef {
    /// Parses and validates a file.
    pub fn from_ron(text: &str) -> Result<Self, GarmentError> {
        /// The version alone, so that a later version's file says so and not which field is new.
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let ron = |e: ron::error::SpannedError| GarmentError::Ron(e.to_string());
        if let Ok(Version { version }) = ron::from_str(text)
            && version != GARMENT_VERSION
        {
            return Err(GarmentError::Version(version));
        }
        let def: Self = ron::from_str(text).map_err(ron)?;
        def.validate()?;
        Ok(def)
    }

    /// The file's one canonical text: `from_ron(to_ron(g)) == g`.
    pub fn to_ron(&self) -> Result<String, GarmentError> {
        self.validate()?;
        let config = ron::ser::PrettyConfig::new()
            .depth_limit(3)
            .indentor("    ".to_string())
            .new_line("\n".to_string());
        ron::ser::to_string_pretty(self, config).map_err(|e| GarmentError::Ron(e.to_string()))
    }

    /// Checks everything that needs no model.
    pub fn validate(&self) -> Result<(), GarmentError> {
        let bad = |what: String| Err(GarmentError::Value(what));
        if self.version != GARMENT_VERSION {
            return Err(GarmentError::Version(self.version));
        }
        for (field, name) in [
            ("mesh", self.mesh.as_deref().unwrap_or("-")),
            ("material", &self.material),
            ("anchor", &self.anchor),
        ] {
            if name.is_empty() {
                return bad(format!("{field} is empty"));
            }
        }
        for lod in &self.lods {
            if lod.mesh.is_empty() || lod.material.is_empty() {
                return bad(format!("{lod:?} needs a mesh and a material"));
            }
        }
        let over = match &self.pinned {
            GarmentPins::Painted { over, .. } => *over,
            GarmentPins::Weighted { joints, over } => {
                if joints.is_empty() {
                    return bad("pinned names no joints".into());
                }
                *over
            }
        };
        if !(0.0..1.0).contains(&over) {
            return bad(format!("pinned over {over} is not from 0 to below 1"));
        }
        self.cloth.check()?;
        if let Some(sheen) = self.sheen.filter(|s| !s.is_valid()) {
            return bad(format!(
                "{sheen:?} needs an amount in 0..=1 and a finite roughness"
            ));
        }
        if self.body.len() > MAX_CLOTH_COLLIDERS {
            return bad(format!(
                "body has {} capsules; the most is {MAX_CLOTH_COLLIDERS}",
                self.body.len()
            ));
        }
        for c in &self.body {
            if !(c.radius.is_finite() && c.radius > 0.0) {
                return bad(format!(
                    "body: the capsule on {:?} has a radius of {}",
                    c.joint, c.radius
                ));
            }
            if let CapsuleEnd::Offset((x, y, z)) = c.end
                && ![x, y, z].iter().all(|v| v.is_finite())
            {
                return bad(format!(
                    "body: the capsule on {:?} ends at {:?}",
                    c.joint,
                    (x, y, z)
                ));
            }
        }
        Ok(())
    }

    /// [`Self::bind`], on `scene` and again on the garment's mesh as the cook would write it: for a
    /// game's test of its source files. The cook joins vertices that are the same in every stream,
    /// so a garment whose edge lies on the body's binds from the source files and may be refused
    /// ([`GarmentError::Shared`]) in the cooked game. It needs no GPU.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn check(&self, scene: &SceneIr, skeleton: &Skeleton) -> Result<Garment, GarmentError> {
        let garment = self.bind(scene, skeleton)?;
        let mut cooked = scene.clone();
        for index in garment.lods.iter().map(|l| l.0).chain([garment.mesh]) {
            let (mesh, _) = euc_asset_pipeline::optimize_mesh(&scene.meshes[index])
                .map_err(|e| GarmentError::Cook(e.to_string()))?;
            cooked.meshes[index] = mesh;
        }
        self.bind(&cooked, skeleton)?;
        Ok(garment)
    }

    /// Finds the garment in `scene` as loaded. `skeleton` is that of the mesh's own skin
    /// (`Skeleton::from_scene`). It needs no GPU; a game's test calls [`Self::check`].
    pub fn bind(&self, scene: &SceneIr, skeleton: &Skeleton) -> Result<Garment, GarmentError> {
        self.validate()?;
        let (index, part, vertices) = find(scene, self.mesh.as_deref(), &self.material)?;
        let mesh = &scene.meshes[index];
        let mut lods = Vec::with_capacity(self.lods.len());
        for lod in &self.lods {
            let (at, part, _) = find(scene, Some(&lod.mesh), &lod.material)?;
            if at == index || lods.iter().any(|(other, _)| *other == at) {
                return Err(GarmentError::Value(format!(
                    "lods: the mesh {:?} is the garment's already",
                    lod.mesh
                )));
            }
            lods.push((at, part));
        }
        let joint = |field: &str, name: &str| {
            skeleton.find(name).ok_or_else(|| GarmentError::Joint {
                field: field.to_string(),
                joint: name.to_string(),
            })
        };
        let anchor = joint("anchor", &self.anchor)?;
        let held: Box<dyn Fn(usize) -> bool> = match &self.pinned {
            GarmentPins::Painted { channel, over } => {
                if mesh.colors.is_empty() {
                    return Err(GarmentError::NoColours {
                        mesh: mesh.name.clone(),
                    });
                }
                let channel = *channel as usize;
                Box::new(move |v| mesh.colors[v][channel] > *over)
            }
            GarmentPins::Weighted { joints, over } => {
                let joints: Vec<u16> = joints
                    .iter()
                    .map(|name| joint("pinned", name))
                    .collect::<Result<_, _>>()?;
                Box::new(move |v| {
                    let on = mesh.joints[v].iter().zip(&mesh.weights[v]);
                    let sum: f32 = on.filter(|(j, _)| joints.contains(j)).map(|(_, w)| w).sum();
                    sum > *over
                })
            }
        };
        let of = vertices.len();
        let pinned: Vec<u32> = vertices.filter(|v| held(*v as usize)).collect();
        if pinned.is_empty() || pinned.len() == of {
            return Err(GarmentError::Pins {
                material: self.material.clone(),
                picked: pinned.len(),
                of,
            });
        }
        Ok(Garment {
            mesh: index,
            part,
            desc: CharacterClothDesc {
                anchor,
                pinned,
                cloth: self.cloth.desc(ClothMesh::default(), Vec::new()),
            },
            body: self.body(skeleton, joint)?,
            sheen: self.sheen,
            lods,
        })
    }

    /// The capsules in their joints' spaces, their ends found as `RagdollRig::new` finds them.
    fn body(
        &self,
        skeleton: &Skeleton,
        joint: impl Fn(&str, &str) -> Result<u16, GarmentError>,
    ) -> Result<ClothBody, GarmentError> {
        let mut model = vec![Transform::IDENTITY; skeleton.len()];
        Pose::rest(skeleton).model_transforms(skeleton, &mut model);
        let capsules = self.body.iter().map(|c| {
            let on = joint("body", &c.joint)?;
            let to = match &c.end {
                CapsuleEnd::Joint(name) => {
                    let rest = &model[usize::from(on)];
                    let end = model[usize::from(joint("body", name)?)].translation;
                    rest.rotation.inverse().rotate(end - rest.translation)
                }
                CapsuleEnd::Offset((x, y, z)) => Vec3::new(*x, *y, *z),
            };
            Ok(ClothCapsule {
                joint: on,
                from: Vec3::ZERO,
                to,
                radius: c.radius,
            })
        });
        Ok(ClothBody::new(capsules.collect::<Result<_, _>>()?))
    }
}

/// The garment of `material` in the mesh called `name`: the mesh, the submesh and its vertices.
fn find(
    scene: &SceneIr,
    name: Option<&str>,
    material: &str,
) -> Result<(usize, u32, std::ops::Range<u32>), GarmentError> {
    let index = find_mesh(scene, name)?;
    let mesh = &scene.meshes[index];
    let part = find_part(scene, mesh, material)?;
    Ok((index, part as u32, run_of(scene, mesh, part, material)?))
}

/// The mesh the file names, or the scene's one skinned mesh.
fn find_mesh(scene: &SceneIr, name: Option<&str>) -> Result<usize, GarmentError> {
    let skinned = || {
        let all = scene.meshes.iter().enumerate();
        all.filter(|(_, m)| m.is_skinned())
    };
    let fits = |m: &MeshIr| name.is_none_or(|name| m.name == name);
    let mut found = skinned().filter(|(_, m)| fits(m));
    match (found.next(), found.next()) {
        (Some((index, _)), None) => Ok(index),
        _ => Err(GarmentError::Mesh {
            wanted: match name {
                Some(name) => format!("not exactly one skinned mesh is named {name:?}"),
                None => "the file names no `mesh`, and the scene does not have just one".into(),
            },
            names: skinned().map(|(_, m)| m.name.clone()).collect(),
        }),
    }
}

/// The submesh that has the garment's material.
fn find_part(scene: &SceneIr, mesh: &MeshIr, material: &str) -> Result<usize, GarmentError> {
    let named = |s: &Submesh| material_name(scene, s) == material;
    let found: Vec<usize> = (0..mesh.submeshes.len())
        .filter(|k| named(&mesh.submeshes[*k]))
        .collect();
    match found[..] {
        [part] => Ok(part),
        _ => Err(GarmentError::Material {
            mesh: mesh.name.clone(),
            material: material.to_string(),
            found: found.len(),
            names: mesh
                .submeshes
                .iter()
                .map(|s| material_name(scene, s).to_string())
                .collect(),
        }),
    }
}

/// The submesh's vertices: one run that no other submesh uses, as `Characters::cloth_part`
/// needs them.
fn run_of(
    scene: &SceneIr,
    mesh: &MeshIr,
    part: usize,
    material: &str,
) -> Result<std::ops::Range<u32>, GarmentError> {
    let indices = |s: &Submesh| {
        let first = s.first_index as usize;
        &mesh.indices[first..first + s.index_count as usize]
    };
    let mut mine = vec![false; mesh.vertex_count()];
    for &i in indices(&mesh.submeshes[part]) {
        mine[i as usize] = true;
    }
    for (k, other) in mesh.submeshes.iter().enumerate() {
        if k == part {
            continue;
        }
        if let Some(&vertex) = indices(other).iter().find(|i| mine[**i as usize]) {
            return Err(GarmentError::Shared {
                mesh: mesh.name.clone(),
                vertex,
                position: mesh.positions[vertex as usize],
                material: material.to_string(),
                other: material_name(scene, other).to_string(),
            });
        }
    }
    let first = mine.iter().position(|m| *m).unwrap_or(0);
    let end = mine.iter().rposition(|m| *m).map_or(0, |last| last + 1);
    if let Some(gap) = mine[first..end].iter().position(|m| !m) {
        return Err(GarmentError::Gap {
            mesh: mesh.name.clone(),
            vertex: (first + gap) as u32,
            material: material.to_string(),
        });
    }
    if end - first > MAX_CLOTH_VERTICES {
        return Err(GarmentError::TooLarge {
            mesh: mesh.name.clone(),
            material: material.to_string(),
            vertices: end - first,
        });
    }
    Ok(first as u32..end as u32)
}

/// The name of a submesh's material; empty without one.
fn material_name<'a>(scene: &'a SceneIr, submesh: &Submesh) -> &'a str {
    submesh
        .material
        .and_then(|m| scene.materials.get(m as usize))
        .map_or("", |m| &m.name)
}
