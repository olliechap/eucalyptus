//! `euc_rhi`'s own sprite and enlarging passes, and the conformance suite's tests of them, on the
//! Vulkan backend (RHI-12b). Their source is included unchanged: `binding`, `command`,
//! `pipeline` and `types` below stand in for the modules it imports from, with this backend's
//! device and encoder in them. They are the first real passes the backend draws.

mod binding {
    pub use euc_rhi::*;
}
mod command {
    pub use crate::target::*;
}
mod pipeline {
    pub use euc_rhi::*;
}
mod types {
    pub use euc_rhi::*;
}

#[allow(dead_code)]
#[path = "../../../euc_rhi/src/enlarge.rs"]
mod enlarge;
#[allow(dead_code)]
#[path = "../../../euc_rhi/src/sprites.rs"]
mod sprites;

#[path = "../../../euc_rhi/tests/cts/shaders.rs"]
mod shaders;
#[path = "../cts/util.rs"]
mod util;

/// The API the shared files and the tests see.
#[allow(unused_imports)]
mod target {
    pub use euc_rhi::*;
    pub use euc_rhi_vulkan::{CommandEncoder, Device, Instance};

    pub use crate::enlarge::Enlarger;
    pub use crate::sprites::{
        render_offscreen as render_sprites_offscreen, SpriteDraw, SpriteRenderer, SpriteVertex,
    };
}

#[path = "../../../euc_rhi/tests/cts/sprites.rs"]
mod cts;

use target::{Buffer, Device, RhiError, Sampler, Texture};
