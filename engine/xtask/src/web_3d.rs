//! VER-32: the 3D WebGPU smoke's verdicts. The page (`xtask/fixtures/web_3d`) checks its own
//! settled frame at named points (VER-40); this module judges each point against the colour the
//! same frame has natively, with a ratchet for points known to draw wrong
//! (`reviews/ver32-webgpu-bug-ruling.md`), and reads the page's frame times, which are reported
//! but not gated: SwiftShader's times say nothing about a player's GPU.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::web::{
    base64_decode, console_lines, evaluate, frame_check, is_flat, listen, page_errors,
    validation_error_lines, PageGpu,
};

// The check points' places are the fixture's business; only the tests here read them.
#[cfg_attr(not(test), allow(dead_code))]
#[path = "../fixtures/web_3d/src/table.rs"]
mod table;
pub use table::{COLOUR_TOLERANCE, KNOWN_BAD, NATIVE_COLOURS, SIZE};

pub const USAGE: &str =
    "cargo run -p xtask -- web-3d [--out <dir>] [shot.png]   (the 3D fixture on WebGPU, VER-32)";

/// Reads `web-3d`'s arguments: the build folder (default `<target>/web-3d`) and the screenshot
/// (default `<target>/web-3d-smoke/settled.png`).
pub fn parse(args: &[String], target: &Path) -> Result<(PathBuf, PathBuf), String> {
    let mut out = target.join("web-3d");
    let mut shot = target.join("web-3d-smoke").join("settled.png");
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().ok_or("--out needs a folder")?.into(),
            other if !other.starts_with('-') => shot = other.into(),
            other => return Err(format!("web-3d: unknown argument {other}\n{USAGE}")),
        }
    }
    Ok((out, shot))
}

/// The fixture's manifest, from the engine directory.
pub const FIXTURE_3D: &str = "xtask/fixtures/web_3d/Cargo.toml";
/// The frame check the fixture logs once it has settled.
pub const SETTLED: &str = "settled";
/// The line the fixture logs once the renderer's pipelines are ready.
pub const READY_LINE: &str = "euc: pipelines ready (frame ";
/// The page's progress line before its check: the frame it reached, its settle frames and the
/// last frame's time.
pub const PROGRESS_LINE: &str = "euc: progress frame ";
/// The line that carries the page's frame times.
pub const FRAME_TIME_LINE: &str = "euc: frame time ";
/// The line that counts the page's validation errors, logged last.
pub const VALIDATION_LINE: &str = "euc: validation errors ";
/// How long the page may take to compile its pipelines and settle, in seconds: SwiftShader
/// settled in about 185 s on a shared 4-core container (the ruling's Q5 allows a little over
/// twice that).
pub const SETTLE_LIMIT_S: u64 = 420;
/// The fixture's approved WebGPU golden, from the engine directory (VER-49): the screenshot of
/// the settled frame on SwiftShader on Linux, at [`SIZE`], approved by the qa-lead.
pub const GOLDEN_3D: &str = "../goldens/web/web_3d.png";
/// The last line of a passing run, before the known-bad points.
pub const GOLDEN_MATCHED: &str =
    "web smoke 3d: the screenshot matches goldens/web/web_3d.png (VER-49)";

/// What the smoke reports when the page logged no adapter line.
pub const UNNAMED_ADAPTER: &str = "an unnamed adapter";

/// Whether the screenshot is held to [`GOLDEN_3D`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoldenCheck3d {
    /// SwiftShader on the CPU, where the golden was taken: within `verify.golden.image_*`.
    Compare,
    /// Another adapter, where the run chose to be (off Linux, or switches set on purpose): not
    /// compared, with the line that says so. A GPU draws another preset (SET-14), so no 3D
    /// hardware compare exists until the fixture pins its preset (#1062 review, F1).
    Skip(String),
}

/// Whether the screenshot can be compared with the golden: a missing golden fails naming its
/// path, a blank screenshot fails (the golden is a drawn frame), and a screenshot of another size
/// fails naming both sizes. SwiftShader on the CPU is compared. On Linux with the default switches
/// an unnamed or other adapter fails, naming it, as the 2D smoke's `web::golden_verdict` does
/// (the #907 review's E2): ci's switches always give SwiftShader there. Anywhere else it is
/// skipped, naming the adapter.
#[allow(clippy::too_many_arguments)]
pub fn golden_check(
    golden: &Path,
    shot: &Path,
    shot_drawn: bool,
    shot_size: (u32, u32),
    golden_size: impl FnOnce() -> Result<(u32, u32), String>,
    adapter: Option<&str>,
    linux: bool,
    overridden: bool,
) -> Result<GoldenCheck3d, String> {
    crate::web::golden_present(golden, shot)?;
    if !shot_drawn {
        return Err(format!(
            "the screenshot {} is blank, so it cannot be compared with {}",
            shot.display(),
            golden.display()
        ));
    }
    let want = golden_size()?;
    if shot_size != want {
        return Err(format!(
            "the screenshot is {}x{}, not the golden's {}x{}",
            shot_size.0, shot_size.1, want.0, want.1
        ));
    }
    // The 3D page reports the browser's GPUAdapterInfo, in lower case ("google swiftshader
    // (cpu, ...)").
    let software = adapter.is_some_and(|a| {
        let a = a.to_ascii_lowercase();
        a.contains("swiftshader") && a.contains("(cpu")
    });
    if software {
        return Ok(GoldenCheck3d::Compare);
    }
    let name = adapter.unwrap_or("an adapter it did not name");
    if linux && !overridden {
        return Err(format!(
            "the 3D run drew on {name}, not SwiftShader, on Linux with the default switches, so the golden cannot be compared; set {} to run on another adapter on purpose",
            crate::web::SMOKE_SWITCHES_VAR
        ));
    }
    Ok(GoldenCheck3d::Skip(format!(
        "golden not compared: the 3D run drew on {name}; the golden is SwiftShader's (Linux), and a GPU draws another preset"
    )))
}

/// One check point's outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Point {
    /// Within [`COLOUR_TOLERANCE`] of its native colour.
    Right,
    /// Wrong, and listed in [`KNOWN_BAD`] under the work package that fixes it.
    KnownBad(&'static str),
}

/// What the settled frame showed: each point's name, colour and outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub points: Vec<(&'static str, [u8; 3], Point)>,
}

impl Verdict {
    /// One line per point, for the log.
    pub fn lines(&self) -> Vec<String> {
        self.points
            .iter()
            .map(|(name, colour, point)| {
                let want = native(name);
                match point {
                    Point::Right => format!("{name} {colour:?} (native {want:?}): right"),
                    Point::KnownBad(wp) => {
                        format!("{name} {colour:?} (native {want:?}): known bad until {wp}")
                    }
                }
            })
            .collect()
    }
}

fn native(name: &str) -> [u8; 3] {
    NATIVE_COLOURS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| *c)
        .unwrap_or_default()
}

fn known_bad(name: &str) -> Option<&'static str> {
    KNOWN_BAD
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, wp)| *wp)
}

fn near(colour: [u8; 3], want: [u8; 3]) -> bool {
    colour
        .iter()
        .zip(want)
        .all(|(c, w)| c.abs_diff(w) <= COLOUR_TOLERANCE)
}

/// Judges the page's settled frame check against [`NATIVE_COLOURS`]. A wrong point fails unless
/// [`KNOWN_BAD`] lists it; a listed point that comes out right fails too, so the list only
/// shrinks once a fix lands.
pub fn judge_settled(lines: &[String]) -> Result<Verdict, String> {
    let check = frame_check(lines, SETTLED).ok_or_else(|| {
        format!("the page logged no frame check {SETTLED} (\"euc: frame check {SETTLED} ...\")")
    })??;
    let mut points = Vec::new();
    let mut wrong = Vec::new();
    for (name, want) in NATIVE_COLOURS {
        let Some((_, at, colour)) = check.points.iter().find(|(n, _, _)| n == name) else {
            wrong.push(format!("the frame check {SETTLED} has no point {name}"));
            continue;
        };
        match (near(*colour, want), known_bad(name)) {
            (true, None) => points.push((name, *colour, Point::Right)),
            (false, Some(wp)) => points.push((name, *colour, Point::KnownBad(wp))),
            (true, Some(wp)) => wrong.push(format!(
                "{name} now draws right ({colour:?}, native {want:?}): remove the {wp} known-bad \
                 entry from KNOWN_BAD (xtask/fixtures/web_3d/src/table.rs)"
            )),
            (false, None) => wrong.push(format!(
                "{name} at ({}, {}) drew {colour:?}, not its native {want:?} within \
                 {COLOUR_TOLERANCE}",
                at[0], at[1]
            )),
        }
    }
    if wrong.is_empty() {
        Ok(Verdict { points })
    } else {
        Err(wrong.join("\n  "))
    }
}

/// The page's frame times in milliseconds: (median, p95, frames).
pub fn frame_times(lines: &[String]) -> Option<(f64, f64, u32)> {
    let line = lines
        .iter()
        .rev()
        .find_map(|l| l.strip_prefix(FRAME_TIME_LINE))?;
    // "<median> ms median, <p95> ms p95 over <n> frames"
    let mut words = line.split_whitespace();
    let median = words.next()?.parse().ok()?;
    let p95 = words.nth(2)?.parse().ok()?;
    let frames = words.nth(3)?.parse().ok()?;
    Some((median, p95, frames))
}

/// The page's frame times as the log reports them: labelled with the adapter and not gated.
pub fn frame_time_report(lines: &[String], adapter: &str) -> String {
    match frame_times(lines) {
        Some((median, p95, frames)) => format!(
            "web smoke 3d: frame time {median:.1} ms median, {p95:.1} ms p95 over {frames} \
             frames on {adapter} (reported, not gated)"
        ),
        None => format!("web smoke 3d: the page logged no frame times on {adapter}"),
    }
}

/// Whether the page has finished: it logs its validation errors last.
pub fn finished(lines: &[String]) -> bool {
    lines.iter().any(|l| l.starts_with(VALIDATION_LINE))
}

/// The page's own count of validation errors must be 0.
pub fn check_validation(lines: &[String]) -> Result<(), String> {
    let count = lines
        .iter()
        .rev()
        .find_map(|l| l.strip_prefix(VALIDATION_LINE))
        .ok_or("the page logged no validation error count")?;
    if count.trim() == "0" {
        return Ok(());
    }
    let mut err = format!("the page counted {} validation errors", count.trim());
    for line in validation_error_lines(lines) {
        err.push_str(&format!("\n  {line}"));
    }
    Err(err)
}

/// Why a page that has not finished within [`SETTLE_LIMIT_S`] failed, naming the last progress
/// it logged.
pub fn not_settled(lines: &[String]) -> String {
    let last = lines
        .iter()
        .rev()
        .find(|l| l.starts_with(PROGRESS_LINE))
        .map(String::as_str)
        .unwrap_or("no progress line");
    let ready = lines
        .iter()
        .find(|l| l.starts_with(READY_LINE))
        .map_or("the pipelines never became ready", String::as_str);
    format!("pipelines did not settle within {SETTLE_LIMIT_S} s ({ready}; last: {last})")
}

/// How long the page may take, after it settles, to time its frames and finish, in seconds:
/// the fixture's timed frames at 10 s a frame (SwiftShader drew 4 to 6 s frames on a shared 4-core
/// container).
pub const FINISH_LIMIT_S: u64 = 300;
/// How often the smoke looks at the page's console while it waits.
const POLL: Duration = Duration::from_secs(2);

/// What a passing run leaves: the settled screenshot, whether it was drawn, and the console.
pub struct Smoke3d {
    pub shot: PathBuf,
    /// Whether the screenshot of the WebGPU canvas shows the frame (not one flat colour).
    pub shot_drawn: bool,
    pub console: PathBuf,
    /// The adapter the page logged (`euc: gpu adapter ...`, without the prefix).
    pub adapter: String,
}

/// Plays the built 3D fixture in `dir` in headless Chromium on WebGPU, saves a screenshot of the
/// settled frame at `shot` and the page's console beside it, and judges the page's lines.
pub fn smoke(dir: &Path, shot: &Path) -> Result<Smoke3d, String> {
    let exe = crate::cdp::find_chromium().ok_or("no Chromium: set CHROME or install one")?;
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|err| format!("could not listen on loopback: {err}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let root = dir.to_path_buf();
    std::thread::spawn(move || listen(&listener, &root, false));
    println!(
        "== web smoke 3d (webgpu): {} in {}",
        dir.display(),
        exe.display()
    );
    let (w, h) = SIZE;
    let browser = crate::cdp::Browser::launch(&exe, (w, h + 200), PageGpu::WebGpu.switches())?;
    let mut page = browser.page()?;
    for domain in ["Runtime.enable", "Log.enable", "Page.enable"] {
        page.call(domain, serde_json::json!({}))?;
    }
    page.call(
        "Emulation.setDeviceMetricsOverride",
        serde_json::json!({ "width": w, "height": h, "deviceScaleFactor": 1, "mobile": false }),
    )?;
    page.call(
        "Page.navigate",
        serde_json::json!({ "url": format!("http://127.0.0.1:{port}/") }),
    )?;
    let wait = format!(
        "new Promise((ok) => setTimeout(() => ok(0), {}))",
        POLL.as_millis()
    );
    let started = Instant::now();
    let fail = |page: &crate::cdp::Page, why: String| {
        let lines = console_lines(&page.events);
        let log = save_console(shot, &lines);
        let mut err = format!("web smoke 3d failed: {why}");
        for error in page_errors(&page.events) {
            err.push_str(&format!("\n  {error}"));
        }
        if let Some(log) = log {
            err.push_str(&format!("\n  the page's console: {}", log.display()));
        }
        err
    };
    // Settle: the pipelines compile and the fixture draws its settle frames, then checks.
    let mut ready_seen = false;
    while frame_check(&console_lines(&page.events), SETTLED).is_none() {
        if !page_errors(&page.events).is_empty() {
            return Err(fail(&page, "the page logged errors".into()));
        }
        if started.elapsed() > Duration::from_secs(SETTLE_LIMIT_S) {
            return Err(fail(&page, not_settled(&console_lines(&page.events))));
        }
        evaluate(&mut page, &wait)?;
        let lines = console_lines(&page.events);
        if !ready_seen && let Some(line) = lines.iter().find(|l| l.starts_with(READY_LINE)) {
            println!(
                "web smoke 3d: {line} after {} s",
                started.elapsed().as_secs()
            );
            ready_seen = true;
        }
    }
    println!(
        "web smoke 3d: settled after {} s",
        started.elapsed().as_secs()
    );
    // The frame on screen is the checked one: the page holds it a while after logging its colours,
    // since a later one has another TAA jitter, which moves the picture by most of the golden's
    // limit.
    let png = page.call(
        "Page.captureScreenshot",
        serde_json::json!({ "format": "png" }),
    )?;
    let png = base64_decode(png["data"].as_str().unwrap_or_default())
        .ok_or("the screenshot was not base64")?;
    if let Some(parent) = shot.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    fs::write(shot, &png).map_err(|err| format!("{}: {err}", shot.display()))?;
    let shot_drawn = !is_flat(&png);
    // Then the timed frames and the validation count.
    let timing = Instant::now();
    while !finished(&console_lines(&page.events)) {
        if timing.elapsed() > Duration::from_secs(FINISH_LIMIT_S) {
            return Err(fail(
                &page,
                format!("the page did not time its frames within {FINISH_LIMIT_S} s"),
            ));
        }
        evaluate(&mut page, &wait)?;
    }
    let lines = console_lines(&page.events);
    let console = save_console(shot, &lines).ok_or("could not save the page's console")?;
    let adapter = lines
        .iter()
        .filter(|l| !l.starts_with("euc: gpu adapter retry"))
        .find_map(|l| l.strip_prefix("euc: gpu adapter "))
        .unwrap_or(UNNAMED_ADAPTER)
        .to_string();
    println!("web smoke 3d: adapter {adapter}");
    let errors = page_errors(&page.events);
    if !errors.is_empty() {
        return Err(fail(&page, "the page logged errors".into()));
    }
    check_validation(&lines).map_err(|why| fail(&page, why))?;
    let verdict = judge_settled(&lines).map_err(|why| fail(&page, why))?;
    if shot_drawn {
        // A drawn screenshot must be the frame the page read back (VER-40's check, within 2).
        // Known-bad points flicker between frames (5 apart at the sphere's highlight on the
        // first run), so only the points judged right count.
        let points: Vec<_> = frame_check(&lines, SETTLED)
            .and_then(Result::ok)
            .map(|c| c.points)
            .unwrap_or_default()
            .into_iter()
            .filter(|(name, _, _)| known_bad(name).is_none())
            .collect();
        shot_matches_readback(&png, &points)
            .map_err(|why| fail(&page, format!("{why} (screenshot: {})", shot.display())))?;
    }
    for line in verdict.lines() {
        println!("web smoke 3d: {line}");
    }
    println!("{}", frame_time_report(&lines, &adapter));
    println!(
        "web smoke 3d: screenshot {} ({})",
        shot.display(),
        if shot_drawn {
            "drawn: headless Chromium composited the WebGPU canvas"
        } else {
            "blank: headless Chromium did not composite the WebGPU canvas"
        }
    );
    Ok(Smoke3d {
        shot: shot.to_path_buf(),
        shot_drawn,
        console,
        adapter,
    })
}

/// How far a drawn screenshot may be from the page's own readback at a check point.
pub const SHOT_TOLERANCE: u8 = 2;

/// Whether the screenshot shows, at each check point, the colour the page read back there.
pub fn shot_matches_readback(
    png: &[u8],
    points: &[(String, [u32; 2], [u8; 3])],
) -> Result<(), String> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|err| format!("the screenshot is not a PNG: {err}"))?
        .to_rgb8();
    for (name, [x, y], want) in points {
        let Some(pixel) = image.get_pixel_checked(*x, *y) else {
            return Err(format!(
                "the check point {name} ({x}, {y}) is outside the screenshot"
            ));
        };
        let got = pixel.0;
        if got
            .iter()
            .zip(want)
            .any(|(g, w)| g.abs_diff(*w) > SHOT_TOLERANCE)
        {
            return Err(format!(
                "the screenshot shows {got:?} at {name} ({x}, {y}), the page read back {want:?}"
            ));
        }
    }
    Ok(())
}

/// The run's last line: the golden matched, naming VER-49, and each known-bad point.
pub fn last_line() -> String {
    if KNOWN_BAD.is_empty() {
        return GOLDEN_MATCHED.to_string();
    }
    let bad: Vec<String> = KNOWN_BAD
        .iter()
        .map(|(name, wp)| format!("{name} ({wp})"))
        .collect();
    format!("{GOLDEN_MATCHED}; known bad: {}", bad.join(", "))
}

/// Saves the page's console beside the screenshot (`<stem>-console.log`).
fn save_console(shot: &Path, lines: &[String]) -> Option<PathBuf> {
    let stem = shot.file_stem()?.to_str()?;
    let path = shot.with_file_name(format!("{stem}-console.log"));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok()?;
    }
    fs::write(&path, lines.join("\n") + "\n").ok()?;
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(colours: &[(&str, [u8; 3])]) -> Vec<String> {
        let points: Vec<String> = colours
            .iter()
            .enumerate()
            .map(|(i, (n, [r, g, b]))| format!("{n}@{i},{i}={r},{g},{b}"))
            .collect();
        vec![format!("euc: frame check {SETTLED} {}", points.join(" "))]
    }

    fn page_as_today() -> Vec<(&'static str, [u8; 3])> {
        NATIVE_COLOURS
            .iter()
            .map(|(n, c)| match known_bad(n) {
                Some(_) => (*n, [12, 101, 88]),
                None => (*n, *c),
            })
            .collect()
    }

    #[test]
    fn the_table_names_every_check_point_once_and_lists_only_check_points_as_known_bad() {
        let names: Vec<&str> = table::CHECK_POINTS.iter().map(|(n, _)| *n).collect();
        let native: Vec<&str> = NATIVE_COLOURS.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, native);
        for (name, wp) in KNOWN_BAD {
            assert!(names.contains(name), "{name}");
            assert!(!wp.is_empty());
        }
    }

    #[test]
    fn known_bad_points_are_reported_and_the_rest_must_match() {
        let verdict = judge_settled(&settled(&page_as_today())).unwrap();
        assert_eq!(verdict.points.len(), NATIVE_COLOURS.len());
        for (name, _, point) in &verdict.points {
            match known_bad(name) {
                Some(wp) => assert_eq!(*point, Point::KnownBad(wp)),
                None => assert_eq!(*point, Point::Right),
            }
        }
        for (name, wp) in KNOWN_BAD {
            let line = format!("known bad until {wp}");
            assert!(
                verdict
                    .lines()
                    .iter()
                    .any(|l| l.starts_with(name) && l.contains(&line)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_known_bad_point_that_draws_right_fails_until_its_entry_goes() {
        if KNOWN_BAD.is_empty() {
            return;
        }
        let mut page = page_as_today();
        let (name, _) = KNOWN_BAD[0];
        let slot = page.iter_mut().find(|(n, _)| *n == name).unwrap();
        slot.1 = native(name);
        let err = judge_settled(&settled(&page)).unwrap_err();
        assert!(err.contains(&format!("{name} now draws right")), "{err}");
        assert!(err.contains("remove the POST-30 known-bad entry"), "{err}");
    }

    #[test]
    fn an_unlisted_wrong_point_or_a_missing_one_fails() {
        let mut page = page_as_today();
        let slot = page.iter_mut().find(|(n, _)| *n == "sky").unwrap();
        slot.1[2] = slot.1[2].wrapping_add(COLOUR_TOLERANCE + 1);
        let err = judge_settled(&settled(&page)).unwrap_err();
        assert!(err.contains("sky at"), "{err}");
        page.retain(|(n, _)| *n != "ground");
        let err = judge_settled(&settled(&page)).unwrap_err();
        assert!(err.contains("has no point ground"), "{err}");
        assert!(judge_settled(&[])
            .unwrap_err()
            .contains("no frame check settled"));
    }

    #[test]
    fn frame_times_are_read_and_reported_not_gated() {
        let lines = vec!["euc: frame time 2943.10 ms median, 3740.55 ms p95 over 30 frames".into()];
        assert_eq!(frame_times(&lines), Some((2943.1, 3740.55, 30)));
        let report = frame_time_report(&lines, "SwiftShader");
        assert!(report.contains("2943.1 ms median, 3740.6 ms p95 over 30 frames on SwiftShader"));
        assert!(report.ends_with("(reported, not gated)"));
        assert!(frame_time_report(&[], "SwiftShader").contains("no frame times"));
    }

    #[test]
    fn validation_errors_fail_and_unsettled_pages_name_their_last_progress() {
        let ok = vec!["euc: validation errors 0".to_string()];
        assert!(finished(&ok) && check_validation(&ok).is_ok());
        let bad = vec!["euc: validation errors 2".to_string()];
        assert!(check_validation(&bad)
            .unwrap_err()
            .contains("2 validation errors"));
        let lines = vec![
            "euc: pipelines ready (frame 71)".to_string(),
            "euc: progress frame 90, settle frames 20, last frame 4120 ms".to_string(),
        ];
        let why = not_settled(&lines);
        assert!(
            why.starts_with("pipelines did not settle within 420 s"),
            "{why}"
        );
        assert!(why.contains("ready (frame 71)"), "{why}");
        assert!(
            why.contains("frame 90, settle frames 20, last frame 4120 ms"),
            "{why}"
        );
        let stuck =
            not_settled(&["euc: progress frame 30, settle frames 0, last frame 9 ms".into()]);
        assert!(stuck.contains("never became ready"), "{stuck}");
    }

    #[test]
    fn a_drawn_screenshot_must_match_the_readback_within_two() {
        let mut image = image::RgbImage::from_pixel(4, 4, image::Rgb([10, 20, 30]));
        image.put_pixel(1, 2, image::Rgb([200, 100, 50]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let point = |c: [u8; 3]| vec![("p".to_string(), [1, 2], c)];
        assert!(shot_matches_readback(&png, &point([202, 98, 50])).is_ok());
        let err = shot_matches_readback(&png, &point([203, 100, 50])).unwrap_err();
        assert!(err.contains("the page read back"), "{err}");
        let outside = vec![("q".to_string(), [9, 9], [0, 0, 0])];
        assert!(shot_matches_readback(&png, &outside)
            .unwrap_err()
            .contains("outside"));
    }

    /// C4 of reviews/ver32-protected-signoff.md: the nightly step's limit holds the settle limit,
    /// the limit on the timed frames (at least 6 s each), a minute for the launch and checks and
    /// 5 minutes of build.
    #[test]
    fn the_nightly_step_has_room_for_the_settle_limit_and_the_timed_frames() {
        let nightly = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ci/nightly.ron"),
        )
        .unwrap();
        let line = nightly
            .lines()
            .find(|l| l.contains("Xtask([\"web-3d\"])"))
            .expect("the web smoke 3d step");
        let minutes: u64 = line
            .split("timeout_min: Some(")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .and_then(|n| n.parse().ok())
            .expect("its timeout_min");
        let frames = table::TIMED_FRAMES as u64;
        let need = SETTLE_LIMIT_S + FINISH_LIMIT_S + 60 + 5 * 60;
        assert!(
            need <= minutes * 60,
            "{need} s does not fit in {minutes} min"
        );
        assert!(FINISH_LIMIT_S >= frames * 6, "{FINISH_LIMIT_S}");
    }

    const SWIFTSHADER: &str = "google swiftshader (cpu, the browser's GPUAdapterInfo)";

    #[test]
    fn a_missing_golden_fails_naming_its_path() {
        let dir = std::env::temp_dir().join(format!("euc-ver49-a-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let golden = dir.join("web_3d.png");
        let shot = dir.join("shot.png");
        let err = golden_check(
            &golden,
            &shot,
            true,
            SIZE,
            || Ok(SIZE),
            Some(SWIFTSHADER),
            true,
            false,
        )
        .unwrap_err();
        fs::remove_dir_all(&dir).unwrap();
        assert!(err.contains(&golden.display().to_string()), "{err}");
        assert!(err.contains("no golden"), "{err}");
    }

    #[test]
    fn the_golden_is_compared_only_with_a_drawn_swiftshader_shot_of_its_size() {
        let dir = std::env::temp_dir().join(format!("euc-ver49-b-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let golden = dir.join("web_3d.png");
        fs::write(&golden, b"png").unwrap();
        let shot = dir.join("shot.png");
        let check = |drawn, size, adapter, linux, overridden| {
            golden_check(
                &golden,
                &shot,
                drawn,
                size,
                || Ok(SIZE),
                adapter,
                linux,
                overridden,
            )
        };
        let results = (
            check(true, SIZE, Some(SWIFTSHADER), true, false),
            check(true, SIZE, Some(SWIFTSHADER), false, true),
            check(false, SIZE, Some(SWIFTSHADER), true, false),
            check(true, (SIZE.0 - 1, SIZE.1), Some(SWIFTSHADER), true, false),
        );
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(results.0, Ok(GoldenCheck3d::Compare));
        assert_eq!(results.1, Ok(GoldenCheck3d::Compare));
        let blank = results.2.unwrap_err();
        assert!(blank.contains("blank"), "{blank}");
        let small = results.3.unwrap_err();
        assert!(small.contains(&format!("{}x{}", SIZE.0, SIZE.1)), "{small}");
    }

    #[test]
    fn an_unnamed_or_gpu_adapter_fails_on_linux_and_is_skipped_elsewhere() {
        let dir = std::env::temp_dir().join(format!("euc-ver49-c-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let golden = dir.join("web_3d.png");
        fs::write(&golden, b"png").unwrap();
        let shot = dir.join("shot.png");
        let check = |adapter, linux, overridden| {
            golden_check(
                &golden,
                &shot,
                true,
                SIZE,
                || Ok(SIZE),
                adapter,
                linux,
                overridden,
            )
        };
        const GPU: &str = "nvidia ada (discrete-gpu)";
        // SwiftShader on a GPU-backed path is not the golden's software adapter.
        const NOT_CPU: &str = "google swiftshader";
        let unnamed = check(None, true, false);
        let gpu = check(Some(GPU), true, false);
        let not_cpu = check(Some(NOT_CPU), true, false);
        let on_purpose = check(Some(GPU), true, true);
        let elsewhere = check(None, false, false);
        fs::remove_dir_all(&dir).unwrap();
        let unnamed = unnamed.unwrap_err();
        assert!(unnamed.contains("an adapter it did not name"), "{unnamed}");
        assert!(
            unnamed.contains(crate::web::SMOKE_SWITCHES_VAR),
            "{unnamed}"
        );
        let gpu = gpu.unwrap_err();
        assert!(gpu.contains(GPU), "{gpu}");
        assert!(not_cpu.is_err(), "{not_cpu:?}");
        match on_purpose {
            Ok(GoldenCheck3d::Skip(line)) => assert!(line.contains(GPU), "{line}"),
            other => panic!("{other:?}"),
        }
        match elsewhere {
            Ok(GoldenCheck3d::Skip(line)) => {
                assert!(line.contains("an adapter it did not name"), "{line}")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_golden_is_the_fixtures_size_and_in_the_protected_folder() {
        assert!(GOLDEN_3D.starts_with("../goldens/web/"));
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let golden = engine.join(GOLDEN_3D);
        assert_eq!(image::image_dimensions(&golden).unwrap(), SIZE);
    }

    #[test]
    fn the_last_line_names_ver_49_and_each_known_bad_point() {
        let line = last_line();
        assert!(line.starts_with(GOLDEN_MATCHED), "{line}");
        assert!(line.contains("VER-49"), "{line}");
        for (name, wp) in KNOWN_BAD {
            assert!(line.contains(&format!("{name} ({wp})")), "{line}");
        }
    }
}
