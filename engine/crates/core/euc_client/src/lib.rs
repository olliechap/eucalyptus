//! `euc_client`: the game client. It opens a game's window and runs it, so a game supplies only
//! its world or session, its scene, its camera and what it draws on top.
//!
//! [`run`] owns the window's event loop. [`Client::open`] makes, in order:
//!
//! - the player's settings (`euc_settings`), from the save folder named after the program;
//! - the window, as the player's display settings say (`euc_platform`), or at a fixed size;
//! - the GPU device for the window and its swapchain (`euc_rhi`);
//! - the package's first-launch PSO warm-up (`euc_package::prewarm`) and the first launch's
//!   quality pick from the GPU probe;
//! - the renderer (`euc_renderer`) with the standard features ([`Features`]) of the game's
//!   pipeline ([`ClientDesc::pipeline`]): for a 3D game ([`WorldFeatures`]) skinned
//!   characters, materials with the standard surface material, lighting and shadows, the
//!   analytic sky and height fog, particles and post (auto exposure, TAA, bloom, AgX); for a
//!   2D game the pixel canvas (`euc_renderer::Canvas2d`), drawn by [`Client::render_2d`];
//!   for a game with both ([`ClientDesc::two_d_with_world`]) the world features and the
//!   canvas after post, whose overlay frames draw text boxes and menus over the world; and
//!   the UI on top for all;
//! - input (`euc_input`) with the game's actions and the menus' bridge, and sound
//!   (`euc_audio`) on the output device, or headless;
//! - the game's content ([`Content`]) from the source the game names
//!   ([`ClientDesc::content`]): its `content/` folder from cargo, or the cook's `content.mpak`
//!   in its package ([`content_source`] finds which), read through io-streaming with the same
//!   calls for both. A browser build has no files: [`run`] fetches the package beside the page
//!   whole and the content reads it from memory (IO-16).
//!
//! The game is then made in the client, the client applies the player's settings (each feature
//! reads its rows from the module settings files through the player's settings), and the game
//! starts. Each frame the client hands the game itself ([`Game::frame`]); the game steps its
//! world and draws with [`Client::render`]. The client pushes the window's input, resizes the
//! swapchain, tells sound about focus, and closes on request.
//!
//! A screenshot run ([`ClientDesc::offscreen`]) draws offscreen with the defaults, and
//! [`Client::shot`] saves a settled frame. Play's Standalone mode opens the same window: pass
//! `|link| euc_client::run(desc.play(link, args.paused), make)` to
//! `euc_kernel::pie::PieGame::run_with_play_window`, and step the world by
//! [`Client::play_ticks`] so the window takes the studio's pause, step and stop. Frames are
//! paced by [`ClientDesc::pacing`].
//!
//! With the `net` feature, [`NetClientLoop`] is the client's networked loop: it connects with a
//! token from online services, runs transport, replication and netcode on a headless kernel app,
//! reports the connection through telemetry and closes it on quit (KERN-35).
//!
//! [`EmptyScene`] is the scene a new 3D game's window shows until it draws its own, and
//! [`EmptyCanvas`] a new 2D game's. With the `mono-font` feature, `PanelSample` is a small
//! sample game whose UI goes through [`Client::update_ui`]: a monospace panel and the drawn
//! touch controls over the empty canvas (KERN-46).
//!
//! The 3D world features, [`WorldFeatures`] and [`EmptyScene`] need the `world` feature, on by
//! default. A 2D game builds with `default-features = false`: its client links the canvas, the
//! UI, input, sound and settings, and none of characters, materials, lighting, the sky, particles
//! or physics; it refuses the 3D pipelines with [`NO_WORLD`].

#![forbid(unsafe_code)]

/// Reports a problem the client goes on after: to stderr, the run's log and the game's hook
/// (`euc_platform::report!`), or in a browser (wasm32), which has none, to the console.
macro_rules! report {
    ($($arg:tt)*) => {{
        #[cfg(not(target_arch = "wasm32"))]
        euc_platform::report!($($arg)*);
        #[cfg(target_arch = "wasm32")]
        $crate::web::warn(&format!($($arg)*));
    }};
}

#[cfg(not(target_arch = "wasm32"))]
mod adapters;
mod args;
mod audio;
#[cfg(feature = "world")]
mod character_cloth;
#[cfg(feature = "world")]
mod character_poses;
mod client;
mod content;
#[cfg(feature = "world")]
mod crowd_frames;
mod features;
mod frame_check;
#[cfg(feature = "world")]
mod garment;
mod input;
mod loading;
#[cfg(feature = "online")]
mod lobby;
#[cfg(not(target_arch = "wasm32"))]
mod making;
mod narration;
#[cfg(feature = "net")]
mod net;
#[cfg(all(feature = "net", target_arch = "wasm32"))]
mod net_web;
#[cfg(feature = "online")]
mod online_events;
#[cfg(not(target_arch = "wasm32"))]
mod opening;
mod overlay;
#[cfg(feature = "mono-font")]
mod panel_sample;
mod play;
#[cfg(all(feature = "world", not(target_arch = "wasm32")))]
mod population_tiers;
#[cfg(feature = "online")]
mod region;
#[cfg(feature = "online")]
mod roaming;
mod run;
#[cfg(feature = "world")]
mod scene_rig;
#[cfg(feature = "world")]
mod scene_spawn;
mod slow_motion;
#[cfg(feature = "gameplay-vfx")]
mod smoke;
mod starter;
mod system_clipboard;
mod telemetry;
#[cfg(feature = "world")]
mod texture_stream;
mod touch_canvas;
#[cfg(target_arch = "wasm32")]
mod web;

pub use args::{parse_size, ClientArgs, CLIENT_USAGE, MAX_HEAR_S};
pub use audio::{bank_media, Audio, HearShot};
#[cfg(feature = "world")]
pub use character_cloth::{
    install_character_cloth, wear_garment, CharacterClothStats, ClothBody, ClothCapsule,
    ClothQualityFeed, CHARACTER_CLOTH,
};
#[cfg(feature = "world")]
pub use character_poses::{
    install_character_poses, write_character_poses, CharacterPoseScratch, CHARACTER_POSES,
};
pub use client::{
    running_release, Camera, Client, ClientDesc, DeviceLost, FailedAdapter, FrameShot,
    SettingsListener, SettingsStep, UiBlend, FILM_WARM, MAX_FRAME_S, OFFSCREEN_VIEW, WINDOW_VIEW,
};
pub use content::{
    content_pin, content_source, content_source_from, packaged_content, parse_content_digests,
    parse_content_variants, pick_content_variant, pinned_memory, ContentKey, ContentVariant,
    CONTENT_DIGESTS_META, KNOWN_CONTENT_FEATURES,
};
#[cfg(feature = "world")]
pub use crowd_frames::{
    bake_crowd_atlas, install_crowd_frames, write_crowd_frames, CrowdBakeError, CrowdFrameScratch,
    CROWD_FRAMES,
};
pub use euc_asset_pipeline::{Content, ContentSource};
pub use euc_platform::page::MouseLook;
#[cfg(feature = "world")]
pub use features::{shading_models, WorldFeatures, FEATURES, FEATURES_WORLD_2D};
pub use features::{Features, FEATURES_2D, NO_WORLD};
#[cfg(feature = "world")]
pub use garment::{
    Garment, GarmentCapsule, GarmentCloth, GarmentDef, GarmentError, GarmentLod, GarmentPins,
    PaintChannel, GARMENT_VERSION,
};
pub use input::{Input, InputDesc, PLAYER};
pub use loading::{LoadProgress, LoadStage, LoadingHook, MakeStep};
#[cfg(feature = "online")]
pub use lobby::{lobby_members, session_id, session_key, session_row};
#[cfg(feature = "net")]
pub use net::{NetClientDesc, NetClientError, NetClientLoop, CLIENT_SCHEDULE};
#[cfg(all(feature = "net", target_arch = "wasm32"))]
pub use net_web::{WebConnect, WebGateway, WebNetConnect, GATEWAY_CERT_HASHES_META, GATEWAY_META};
#[cfg(feature = "online")]
pub use online_events::{online_call, online_failure, report_online_error};
pub use overlay::OVERLAY_NODE_ID;
#[cfg(feature = "mono-font")]
pub use panel_sample::{PanelSample, PANEL_SAMPLE_STYLE};
#[cfg(all(feature = "world", not(target_arch = "wasm32")))]
pub use population_tiers::{
    character_tier, install_population_tiers, write_population_tiers, PopulationTierScratch,
    POPULATION_TIERS,
};
#[cfg(feature = "online")]
pub use region::region_choice;
#[cfg(feature = "online")]
pub use roaming::{ProfileRoaming, RoamingError, RoamingSync, ROAMING_TRIES};
pub use run::{frame, run, run_in_steps, start_game, Game};
pub use slow_motion::SlowsWithGame;

/// Writes one line for whoever runs the game to read: the browser's console on a page, stdout
/// natively. The browser smoke reads some of a fixture's lines (RHI-34).
pub fn console_line(line: &str) {
    #[cfg(target_arch = "wasm32")]
    web::info(line);
    #[cfg(not(target_arch = "wasm32"))]
    println!("{line}");
}
#[cfg(feature = "world")]
pub use scene_spawn::{
    mesh_data_from_ir, morph_targets_from_ir, pbr_from_ir, SceneInstance, SceneNode, SceneOptions,
    GI_CARDS_KIND, GI_SDF_KIND,
};
#[cfg(feature = "gameplay-vfx")]
pub use smoke::{draw_smoke, install_smoke_occluders, SMOKE_OCCLUDERS};
#[cfg(feature = "world")]
pub use starter::EmptyScene;
pub use starter::{EmptyCanvas, EMPTY_CANVAS_SIZE, QUIT, SHOT_WARM_FRAMES};
pub use telemetry::{forward_settings, open_telemetry, telemetry_settings};
#[cfg(feature = "world")]
pub use texture_stream::TextureStreamStats;
pub use touch_canvas::{TouchCanvas, TouchCanvasLook, TouchCanvasStyle, TOUCH_CANVAS_TURN_TEXT};
