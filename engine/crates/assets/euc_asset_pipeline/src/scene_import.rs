//! What every build knows about mesh and scene sources, with or without the `mesh` feature: the
//! importers' versions, which are part of each source's cache key, and the error a build without
//! the importers gives (KERN-18).

/// The glTF importer's version. Bump it on any change to its output. 4: morph targets
/// (APIPE-56).
pub const GLTF_IMPORTER_VERSION: u32 = 4;
/// The FBX importer's version. Bump it on any change to its output.
pub const FBX_IMPORTER_VERSION: u32 = 3;
/// The OBJ importer's version, part of every cooked OBJ's cache key. 2: an `mtllib` file named
/// more than once makes its materials once. 3: warnings past `MAX_OBJ_WARNINGS` are counted in
/// one entry.
pub const OBJ_IMPORTER_VERSION: u32 = 3;

/// The error for a mesh or scene source in a build without the `mesh` feature.
#[cfg(not(mesh))]
pub(crate) fn mesh_off(path: &str) -> crate::AssetError {
    crate::AssetError::Mesh(format!(
        "{path}: this build has no mesh importers; turn on euc_asset_pipeline's `mesh` feature \
         (euc_client's `world` does)"
    ))
}
