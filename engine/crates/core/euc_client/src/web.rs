//! The browser build's (wasm32) console: a page has no stderr, so the client's errors and a
//! panic's message go to the console, where a player or a developer sees them.
//!
//! The page's loading line (`<p id="euc-status">`, which `xtask web`'s page holds) is the
//! client's: it shows the content package's download, goes once the game has started, and says
//! why when the game could not start (IO-16).

use std::sync::{Arc, Once};

use euc_asset_pipeline::ContentSource;
use euc_io::ranged::{RangeFetcher, RangedBytes};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::client::ClientDesc;

/// What the loading line starts with when the game could not start; the browser smoke reads it.
const COULD_NOT_START: &str = "The game could not start: ";

/// Writes `message` to the browser's console as information; the browser smoke reads some.
pub(crate) fn info(message: &str) {
    web_sys::console::info_1(&message.into());
}

/// The console line naming the backend the page's device opened on (RHI-34); the browser
/// smoke reads it to tell its WebGPU run from its WebGL2 one.
pub(crate) fn backend_line(backend: euc_rhi::BackendKind) -> String {
    format!("euc: gpu backend {}", backend.name())
}

/// The console line naming the adapter the page's device opened on, its type and driver
/// (VER-40 C1), so the browser smoke's log shows which adapter drew. A browser's WebGPU gives
/// `wgpu` only the adapter's description, which Chrome leaves empty, so on WebGPU the line
/// names the vendor and architecture the browser's `GPUAdapterInfo` gives.
pub(crate) async fn adapter_line(info: &euc_rhi::AdapterInfo) -> String {
    let browser = if info.backend == euc_rhi::BackendKind::WebGpu {
        browser_adapter().await
    } else {
        None
    };
    match browser {
        Some(name) => format!(
            "euc: gpu adapter {name} ({}, the browser's GPUAdapterInfo)",
            info.device_type.name()
        ),
        None => format!(
            "euc: gpu adapter {} ({}, {})",
            info.name,
            info.device_type.name(),
            info.driver_version
        ),
    }
}

/// Whether the page runs on a phone or tablet ([`euc_settings::is_phone`]).
pub(crate) fn on_phone() -> bool {
    web_sys::window().is_some_and(|window| {
        let navigator = window.navigator();
        let touch = navigator.max_touch_points().max(0) as u32;
        let coarse = window.match_media("(pointer: coarse)").ok().flatten();
        let coarse = coarse.is_some_and(|query| query.matches());
        navigator
            .user_agent()
            .is_ok_and(|agent| euc_settings::is_phone(&agent, touch, coarse))
    })
}

/// The vendor, architecture and description of the adapter `navigator.gpu` gives, when it
/// gives one with any of them.
async fn browser_adapter() -> Option<String> {
    let navigator = web_sys::window()?.navigator();
    let gpu = js_sys::Reflect::get(&navigator, &"gpu".into()).ok()?;
    let request: js_sys::Function = js_sys::Reflect::get(&gpu, &"requestAdapter".into())
        .ok()?
        .dyn_into()
        .ok()?;
    let promise: js_sys::Promise = request.call0(&gpu).ok()?.dyn_into().ok()?;
    let adapter = JsFuture::from(promise).await.ok()?;
    let info = js_sys::Reflect::get(&adapter, &"info".into()).ok()?;
    let field = |key: &str| {
        js_sys::Reflect::get(&info, &key.into())
            .ok()
            .and_then(|v| v.as_string())
            .filter(|v| !v.is_empty())
    };
    let parts: Vec<String> = ["vendor", "architecture", "description"]
        .into_iter()
        .filter_map(field)
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The page's ordered package list (`<meta name="euc-content-variants">`, APIPE-50 C8), which a
/// web release with an ETC2 package writes; empty without one.
fn page_content_variants() -> Vec<crate::content::ContentVariant> {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| {
            d.query_selector("meta[name=\"euc-content-variants\"]")
                .ok()?
        })
        .and_then(|meta| meta.get_attribute("content"))
        .map(|text| crate::content::parse_content_variants(&text))
        .unwrap_or_default()
}

/// The page's package pins (`<meta name="euc-content-digests">`, IO-24), which every web release
/// writes: `None` without the meta, an error when it is malformed.
fn page_content_digests(
) -> Result<Option<std::collections::BTreeMap<String, euc_io::package::PackageDigest>>, String> {
    let text = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| {
            d.query_selector(&format!(
                "meta[name=\"{}\"]",
                crate::content::CONTENT_DIGESTS_META
            ))
            .ok()?
        })
        .map(|meta| meta.get_attribute("content").unwrap_or_default());
    text.map(|text| crate::content::parse_content_digests(&text))
        .transpose()
}

/// The WebGPU features the adapter `navigator.gpu` gives has, among those the page checks
/// (`crate::content::KNOWN_CONTENT_FEATURES`); none without WebGPU (WebGL2 has no compressed
/// formats the cook writes).
async fn adapter_features() -> Vec<&'static str> {
    let adapter = async {
        let navigator = web_sys::window()?.navigator();
        let gpu = js_sys::Reflect::get(&navigator, &"gpu".into()).ok()?;
        let request: js_sys::Function = js_sys::Reflect::get(&gpu, &"requestAdapter".into())
            .ok()?
            .dyn_into()
            .ok()?;
        let promise: js_sys::Promise = request.call0(&gpu).ok()?.dyn_into().ok()?;
        let adapter = JsFuture::from(promise).await.ok()?;
        let features = js_sys::Reflect::get(&adapter, &"features".into()).ok()?;
        let has: js_sys::Function = js_sys::Reflect::get(&features, &"has".into())
            .ok()?
            .dyn_into()
            .ok()?;
        Some((features, has))
    };
    let Some((features, has)) = adapter.await else {
        return Vec::new();
    };
    crate::content::KNOWN_CONTENT_FEATURES
        .into_iter()
        .filter(|name| {
            has.call1(&features, &(*name).into())
                .ok()
                .is_some_and(|v| v.is_truthy())
        })
        .collect()
}

/// The package URL to fetch: with a package list on the page, the first entry the adapter can
/// load, the choice and the adapter's three compression flags logged; else `url`.
async fn chosen_package(url: String) -> String {
    let variants = page_content_variants();
    if variants.is_empty() {
        return url;
    }
    let features = adapter_features().await;
    let flags = crate::content::KNOWN_CONTENT_FEATURES
        .map(|f| format!("{f}={}", features.contains(&f)))
        .join(" ");
    match crate::content::pick_content_variant(&variants, |f| features.contains(&f)) {
        Some(choice) => {
            info(&format!("euc: content package {} ({flags})", choice.url));
            choice.url.clone()
        }
        None => {
            warn(&format!(
                "euc: no content package on the page fits this adapter ({flags}); fetching {url}"
            ));
            url
        }
    }
}

/// Waits `ms` milliseconds on the page's timer, without blocking its thread.
pub(crate) async fn sleep_ms(ms: i32) {
    let wait = js_sys::Promise::new(&mut |resolve, _| {
        // Without a window (a worker) there is no timer: settle at once rather than never.
        let timer = web_sys::window().map(|window| {
            window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms)
        });
        if !matches!(timer, Some(Ok(_))) {
            let _ = resolve.call0(&wasm_bindgen::JsValue::UNDEFINED);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(wait).await;
}

/// Writes `message` to the browser's console as a warning: the client goes on after it.
pub(crate) fn warn(message: &str) {
    web_sys::console::warn_1(&message.into());
}

/// Writes `message` to the browser's console as an error: the game has stopped.
pub(crate) fn error(message: &str) {
    web_sys::console::error_1(&message.into());
}

/// The game could not start: says why in the console and on the page's loading line.
pub(crate) fn fail(message: &str) {
    error(message);
    set_status(&format!("{COULD_NOT_START}{message}"));
}

/// The User Timing mark a page sets at its first whole frame (VER-52): its `startTime` is the
/// milliseconds from navigation, which `xtask web-budget` reads as the time to first frame. It is
/// set in every build, release included, since that is the build a player loads.
pub(crate) const FIRST_FRAME_MARK: &str = "euc:first-frame";

/// Sets [`FIRST_FRAME_MARK`] through the global `performance`, once per page. A global without
/// `performance.mark` sets nothing. `xtask web`'s smoke checks that a page holds exactly one.
pub(crate) fn mark_first_frame() {
    static MARKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if MARKED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let global = js_sys::global();
    let mark = js_sys::Reflect::get(&global, &"performance".into()).and_then(|performance| {
        let mark = js_sys::Reflect::get(&performance, &"mark".into())?;
        match mark.dyn_ref::<js_sys::Function>() {
            Some(mark) => mark.call1(&performance, &FIRST_FRAME_MARK.into()),
            None => Ok(JsValue::UNDEFINED),
        }
    });
    if let Err(err) = mark {
        warn(&format!("could not mark the first frame: {err:?}"));
    }
}

/// The game has started: the page's loading line goes, and the first frame is marked (VER-52).
pub(crate) fn started() {
    mark_first_frame();
    if let Some(status) = status() {
        status.remove();
    }
}

/// Sends panic messages to the browser's console, once per page, and to the loading line while
/// the game has not started.
pub(crate) fn install_panic_hook() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|info| fail(&info.to_string())));
    });
}

/// Whether `event` is a player's gesture, during which the browser lets the page enter
/// fullscreen and lock the pointer: a mouse press, the end of a touch, or a key press other than
/// Escape, which is how the player leaves them.
pub(crate) fn is_gesture(event: &winit::event::WindowEvent) -> bool {
    use winit::event::{ElementState, TouchPhase, WindowEvent};
    use winit::keyboard::{KeyCode, PhysicalKey};
    match event {
        WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
        WindowEvent::Touch(touch) => touch.phase == TouchPhase::Ended,
        WindowEvent::KeyboardInput { event, .. } => {
            event.state == ElementState::Pressed
                && !event.repeat
                && event.physical_key != PhysicalKey::Code(KeyCode::Escape)
        }
        _ => false,
    }
}

/// The colours of the page's canvas at `points` (drawing pixels), red first, `None` outside it
/// (VER-40). Read through a 2D canvas, which copies the canvas as it was presented in this
/// task: call it right after the present. `wgpu`'s WebGL2 surface cannot be copied from, so its
/// frame check reads the canvas this way.
pub(crate) fn canvas_colours(points: &[[u32; 2]]) -> Result<Vec<Option<[u8; 3]>>, String> {
    let canvas = page_canvas().ok_or("the page has no canvas")?;
    let document = web_sys::window()
        .and_then(|window| window.document())
        .ok_or("the page has no document")?;
    let probe: web_sys::HtmlCanvasElement = document
        .create_element("canvas")
        .map_err(|e| format!("{e:?}"))?
        .dyn_into()
        .map_err(|_| "a canvas element is not a canvas")?;
    probe.set_width(1);
    probe.set_height(1);
    let context: web_sys::CanvasRenderingContext2d = probe
        .get_context("2d")
        .map_err(|e| format!("{e:?}"))?
        .ok_or("no 2D context")?
        .dyn_into()
        .map_err(|_| "the 2D context is not one")?;
    let (w, h) = (canvas.width(), canvas.height());
    points
        .iter()
        .map(|&[x, y]| {
            if x >= w || y >= h {
                return Ok(None);
            }
            context.clear_rect(0.0, 0.0, 1.0, 1.0);
            context
                .draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
                    &canvas,
                    f64::from(x),
                    f64::from(y),
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                )
                .map_err(|e| format!("{e:?}"))?;
            let pixel = context
                .get_image_data(0.0, 0.0, 1.0, 1.0)
                .map_err(|e| format!("{e:?}"))?
                .data();
            Ok(Some([pixel[0], pixel[1], pixel[2]]))
        })
        .collect()
}

/// The CSS `touch-action` the game's canvas gets: the browser neither scrolls nor zooms the page
/// when a finger moves on it, so every touch reaches the game (PLAT-37).
pub(crate) const CANVAS_TOUCH_ACTION: &str = "none";

/// Readies the game's canvas for touch ([`CANVAS_TOUCH_ACTION`]), whether the page wrote it or
/// winit added it.
pub(crate) fn take_touch(window: &winit::window::Window) {
    use winit::platform::web::WindowExtWebSys;
    if let Some(canvas) = window.canvas()
        && let Err(e) = canvas
            .style()
            .set_property("touch-action", CANVAS_TOUCH_ACTION)
    {
        warn(&format!("could not set the canvas's touch-action: {e:?}"));
    }
}

/// The page's `<canvas id="euc-canvas">`, when it has one.
pub(crate) fn page_canvas() -> Option<web_sys::HtmlCanvasElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id("euc-canvas")?
        .dyn_into()
        .ok()
}

/// The content package URL the page names in `<meta name="euc-content" content="...">`, which a
/// web release writes for its content-hashed package (PKG-24).
pub(crate) fn page_content_url() -> Option<String> {
    web_sys::window()?
        .document()?
        .query_selector("meta[name=\"euc-content\"]")
        .ok()??
        .get_attribute("content")
}

/// The page's loading line, while it shows.
fn status() -> Option<web_sys::Element> {
    web_sys::window()?
        .document()?
        .get_element_by_id("euc-status")
}

/// Sets the page's loading line, putting it back when the game had started and removed it (a
/// recovery that failed, RHI-34).
pub(crate) fn set_status(text: &str) {
    let status = status().or_else(|| {
        let document = web_sys::window()?.document()?;
        let status = document.create_element("p").ok()?;
        status.set_id("euc-status");
        document.body()?.append_child(&status).ok()?;
        Some(status)
    });
    if let Some(status) = status {
        status.set_text_content(Some(text));
    }
}

/// Starts the game with `start` once its content is in memory (IO-16). A page has no files, so
/// a [`ContentSource::Package`] names the package's URL, relative to the page. A package in
/// range chunks (the `web-client` cook) served with range requests is read over HTTP (IO-17):
/// its tables, then `desc.start_content` with what it needs (or, when that is empty, the package from the start of
/// its data, as much as `io.web_chunk_budget_mb` holds),
/// and the game starts on [`ContentSource::Ranged`], fetching the rest as it is read. Any other
/// package is fetched whole, its download shown on the loading line, and the game starts on
/// [`ContentSource::Memory`] of its bytes, which `Content` checks as it checks a file. Without
/// content the game starts at once. A content folder cannot be read in a browser, so it is an
/// error, as is a package the page cannot fetch; an error after the fetch began goes to the
/// console and the loading line ([`fail`]), and one before is returned.
///
/// A page that pins its packages (`euc-content-digests`, IO-24) has the chosen package checked
/// against its pin on every route before any block is read: the ranged reader checks it from
/// the tables before any chunk past them is fetched, and a package fetched whole is checked
/// before it is mounted. A package that is not the pinned one, a pinned package without leaves,
/// a malformed meta, or a meta that does not pin the chosen URL stops loading: nothing falls
/// back to another URL, variant or route, or to an unpinned mount. Without the meta the package
/// loads unpinned, with one console warning.
///
/// A build that carries a content key (`ClientDesc::content_key`, IO-37) also has the package's
/// signature checked on every route, after the pin: over HTTP from the tables before any chunk
/// past them is fetched, and whole before it is mounted. A package that is not signed with that
/// key stops loading in the same way, whether or not the page pins it. A build without a key
/// says so once in the console, as information.
pub(crate) fn with_content<S>(mut desc: ClientDesc, start: S) -> Result<(), String>
where
    S: FnOnce(ClientDesc) -> Result<(), String> + 'static,
{
    let url = match &desc.content {
        Some(ContentSource::Package(url)) => url.to_string_lossy().into_owned(),
        Some(ContentSource::Folder(dir)) => {
            return Err(format!(
                "a browser build has no files, so it cannot read the content folder {}: it plays the cook's package from beside the page (build it with `xtask web --content <content.mpak>`)",
                dir.display()
            ));
        }
        _ => return start(desc),
    };
    // A key that does not read stops the game: it is never taken for no key (IO-37).
    let key = desc.content_key.map(|k| k.verifying_key()).transpose()?;
    if key.is_none() {
        info(crate::content::NO_CONTENT_KEY);
    }
    wasm_bindgen_futures::spawn_local(async move {
        let url = chosen_package(url).await;
        let pin = match page_content_digests()
            .and_then(|digests| crate::content::content_pin(digests.as_ref(), &url))
        {
            Ok(pin) => pin,
            Err(e) => {
                fail(&e);
                return;
            }
        };
        if pin.is_none() {
            warn(&format!(
                "euc: content not pinned: the page names no {} (a release from euc-package pins it)",
                crate::content::CONTENT_DIGESTS_META
            ));
        }
        let limits =
            euc_io::IoSettings::from_values(desc.settings.game_values.values()).ranged_limits();
        // A refusal on any route ends here: no other route, URL or variant is tried.
        let source = match ranged_package(&url, &desc.start_content, limits, pin, key).await {
            Ok(Some(bytes)) => Ok(ContentSource::Ranged(bytes)),
            Ok(None) => fetch_package(&url).await.and_then(|bytes| {
                let build = bytes
                    .get(..euc_io::package::HEADER_SIZE as usize)
                    .and_then(|header| euc_io::package::PackageHeader::read(header).ok())
                    .map(|header| header.build_id);
                let source = crate::content::pinned_memory(&url, bytes, pin, key.as_ref())?;
                if let Some(build) = build {
                    checked(pin.as_ref(), key.as_ref(), build);
                }
                Ok(source)
            }),
            Err(e) => Err(e),
        };
        let started = source.and_then(|source| {
            desc.content = Some(source);
            start(desc)
        });
        if let Err(e) = started {
            fail(&e);
        }
    });
    Ok(())
}

/// Logs what a package was checked against: its page's pin (IO-24) and the build's content key
/// (IO-37).
fn checked(
    pin: Option<&euc_io::package::PackageDigest>,
    key: Option<&euc_io::VerifyingKey>,
    build_id: u128,
) {
    if let Some(pin) = pin {
        info(&crate::content::pinned_line(pin, build_id));
    }
    if let Some(key) = key {
        info(&crate::content::signed_line(key, build_id));
    }
}

/// The bytes `range` of the package at `url` and the file's length from `Content-Range`:
/// `Ok(None)` for a server without range requests, which answers with the whole file. Once a
/// length is known (`expected_len`), an answer that gives another fails the fetch (IO-24).
async fn fetch_range(
    url: &str,
    range: std::ops::Range<u64>,
    expected_len: Option<u64>,
) -> Result<Option<(Vec<u8>, Option<u64>)>, String> {
    let failed = |what: &str, e: JsValue| {
        let why = e
            .as_string()
            .or_else(|| {
                e.dyn_ref::<js_sys::Error>()
                    .map(|e| String::from(e.message()))
            })
            .unwrap_or_else(|| format!("{e:?}"));
        format!("the content package {url} bytes {range:?}: {what}: {why}")
    };
    let window = web_sys::window().ok_or("a browser build needs the page's window")?;
    let init = web_sys::RequestInit::new();
    let headers = web_sys::Headers::new().map_err(|e| failed("no headers", e))?;
    headers
        .set("Range", &format!("bytes={}-{}", range.start, range.end - 1))
        .map_err(|e| failed("the Range header", e))?;
    init.set_headers(&headers);
    let response: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(url, &init))
        .await
        .map_err(|e| failed("the fetch failed", e))?
        .dyn_into()
        .map_err(|e| failed("the fetch gave no response", e))?;
    if response.status() != 206 {
        if response.ok() {
            // The whole file is coming: stop it, since it is fetched whole again.
            if let Some(body) = response.body() {
                let _ = body.cancel();
            }
            return Ok(None);
        }
        return Err(format!(
            "the content package {url} could not be fetched (HTTP {} {}): a browser build plays the cook's package from beside the page (build it with `xtask web --content <content.mpak>`)",
            response.status(),
            response.status_text()
        ));
    }
    // "bytes 0-4095/1048576": the range must be the one asked for, so a proxy that answers
    // another is caught here, not by a block's hash; and the length the one the tables' answer
    // gave, or the server is serving another build under this URL (IO-24).
    let content_range = response
        .headers()
        .get("content-range")
        .ok()
        .flatten()
        .unwrap_or_default();
    let len = crate::content::check_range_answer(url, &range, &content_range, expected_len)?;
    let buffer = JsFuture::from(
        response
            .array_buffer()
            .map_err(|e| failed("the response has no body", e))?,
    )
    .await
    .map_err(|e| failed("the download stopped", e))?;
    let bytes = js_sys::Uint8Array::new(&buffer).to_vec();
    if bytes.len() as u64 != range.end - range.start {
        return Err(format!(
            "the content package {url} bytes {range:?}: {} bytes came back",
            bytes.len()
        ));
    }
    Ok(Some((bytes, len)))
}

/// Fetches a package's range chunks with range requests, each on a later turn of the page's
/// event loop, and delivers them to the package's [`RangedBytes`] (IO-17).
struct WebFetcher {
    url: String,
    /// The file's length the tables' answer gave: every chunk's answer must give it too.
    len: u64,
    bytes: Arc<std::sync::OnceLock<std::sync::Weak<RangedBytes>>>,
}

impl RangeFetcher for WebFetcher {
    fn fetch(&self, range: std::ops::Range<u64>) {
        let url = self.url.clone();
        let len = self.len;
        let bytes = Arc::clone(&self.bytes);
        wasm_bindgen_futures::spawn_local(async move {
            let result = match fetch_range(&url, range.clone(), Some(len)).await {
                Ok(Some((bytes, _))) => Ok(bytes),
                Ok(None) => Err("the server stopped answering range requests".to_string()),
                Err(e) => Err(e),
            };
            if let Some(bytes) = bytes.get().and_then(std::sync::Weak::upgrade) {
                bytes.deliver(range.start, result);
            }
        });
    }
}

/// The package at `url` read over HTTP once `start` and what it needs are in, with its progress
/// on the loading line (IO-17); `Ok(None)` for a package without range chunks or a server
/// without range requests, which is fetched whole. With `pin`, the bytes are pinned (IO-24):
/// the package is checked from its tables when `Content` opens it, before its start set or
/// any other chunk is fetched, and an error, never `Ok(None)`, when it is not the pinned one.
/// With `key`, its signature is checked right after, from the same tables (IO-37).
async fn ranged_package(
    url: &str,
    start: &[String],
    limits: euc_io::ranged::RangedLimits,
    pin: Option<euc_io::package::PackageDigest>,
    key: Option<euc_io::VerifyingKey>,
) -> Result<Option<Arc<RangedBytes>>, String> {
    use euc_io::package::{PackageHeader, HEADER_SIZE};
    set_status("Loading content...");
    let Some((first, len)) = fetch_range(url, 0..HEADER_SIZE, None).await? else {
        return Ok(None);
    };
    let Some(len) = len else {
        // No length to bound the last chunk with: fetch it whole.
        return Ok(None);
    };
    let header = PackageHeader::read(&first).map_err(|e| format!("{url}: {e}"))?;
    if header.range_chunks().is_none() {
        return Ok(None);
    }
    if header.table_len() > len {
        return Err(format!(
            "{url}: its tables end at {} but the server gives its length as {len} bytes",
            header.table_len()
        ));
    }
    let Some((tables, _)) = fetch_range(url, 0..header.table_len(), Some(len)).await? else {
        return Ok(None);
    };
    let slot = Arc::new(std::sync::OnceLock::new());
    let mut ranged = RangedBytes::new(
        url,
        len,
        tables.into(),
        Box::new(WebFetcher {
            url: url.to_string(),
            len,
            bytes: Arc::clone(&slot),
        }),
    )
    .map_err(|e| format!("{url}: {e}"))?
    .with_limits(limits);
    if let Some(pin) = pin {
        ranged = ranged.with_pin(pin);
    }
    let bytes = Arc::new(ranged);
    let _ = slot.set(Arc::downgrade(&bytes));
    // Opening the content opens `PackageReader::from_ranged`, which checks the pin from the
    // tables held, and then the signature: nothing past them has been fetched yet.
    let source = ContentSource::Ranged(Arc::clone(&bytes));
    let settings = euc_io::IoSettings::default();
    let content = match &key {
        Some(key) => euc_asset_pipeline::Content::open_trusted(source, &settings, None, key),
        None => euc_asset_pipeline::Content::open_with(source, &settings),
    }
    .map_err(|e| format!("{url}: {e}"))?;
    checked(pin.as_ref(), key.as_ref(), bytes.header().build_id);
    loop {
        let progress = content
            .fetch_start(start)
            .map_err(|e| format!("{url}: {e}"))?;
        if progress.done {
            info(&format!(
                "euc: content start set in, {} of {len} bytes over HTTP",
                progress.bytes_in
            ));
            break;
        }
        set_status(&loading_line(
            progress.bytes_in,
            (progress.bytes_total > 0).then_some(progress.bytes_total),
        ));
        sleep_ms(16).await;
    }
    Ok(Some(bytes))
}

/// The package at `url`, streamed into one buffer with its progress on the loading line.
async fn fetch_package(url: &str) -> Result<Arc<[u8]>, String> {
    let failed = |what: &str, e: JsValue| {
        let why = e
            .as_string()
            .or_else(|| {
                e.dyn_ref::<js_sys::Error>()
                    .map(|e| String::from(e.message()))
            })
            .unwrap_or_else(|| format!("{e:?}"));
        format!("the content package {url}: {what}: {why}")
    };
    let window = web_sys::window().ok_or("a browser build needs the page's window")?;
    set_status("Loading content...");
    let response: web_sys::Response = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| failed("the fetch failed", e))?
        .dyn_into()
        .map_err(|e| failed("the fetch gave no response", e))?;
    if !response.ok() {
        return Err(format!(
            "the content package {url} could not be fetched (HTTP {} {}): a browser build plays the cook's package from beside the page (build it with `xtask web --content <content.mpak>`)",
            response.status(),
            response.status_text()
        ));
    }
    let total = response
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|len| len.parse::<u64>().ok());
    let body = response
        .body()
        .ok_or_else(|| format!("the content package {url}: the response has no body"))?;
    let reader: web_sys::ReadableStreamDefaultReader = body.get_reader().unchecked_into();
    let mut bytes = Vec::with_capacity(total.map_or(0, |len| len as usize));
    loop {
        let chunk = JsFuture::from(reader.read())
            .await
            .map_err(|e| failed("the download stopped", e))?;
        let done = js_sys::Reflect::get(&chunk, &"done".into())
            .ok()
            .and_then(|done| done.as_bool())
            .unwrap_or(true);
        if done {
            break;
        }
        let part: js_sys::Uint8Array = js_sys::Reflect::get(&chunk, &"value".into())
            .and_then(JsCast::dyn_into)
            .map_err(|e| failed("the download gave no bytes", e))?;
        let at = bytes.len();
        bytes.resize(at + part.length() as usize, 0);
        part.copy_to(&mut bytes[at..]);
        set_status(&loading_line(bytes.len() as u64, total));
    }
    Ok(bytes.into())
}

/// "Loading content... 42%" from the bytes read and the response's length, when it gave one
/// (a compressed response's length is of the compressed bytes, so the share stops at 100%).
fn loading_line(read: u64, total: Option<u64>) -> String {
    match total {
        Some(total) if total > 0 => {
            format!("Loading content... {}%", (read * 100 / total).min(100))
        }
        _ => format!("Loading content... {} KB", read / 1024),
    }
}
