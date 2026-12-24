//! VER-75: the phone measurement page. `web-phone` builds `xtask/fixtures/web_phone` for the
//! browser with its own page into one folder a phone can open: from any HTTPS host, over a USB
//! cable, or on the local network. `--smoke` runs the whole page once in headless Chromium
//! dressed as a phone, which checks the page and the Phone preset, not a speed.

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::web::{
    base64_decode, console_lines, evaluate, is_flat, listen, page_errors, validation_error_lines,
    PageGpu, DEFAULT_PORT,
};

pub const USAGE: &str = "cargo run -p xtask -- web-phone [--out <dir>] [--smoke [shot.png]] [--serve [port] [--listen <address>]]   (the page that times 3D on a real phone, VER-75)";
/// The fixture's manifest and page, from the engine directory.
pub const FIXTURE: &str = "xtask/fixtures/web_phone/Cargo.toml";
pub const PAGE: &str = "xtask/fixtures/web_phone/page.html";
/// What each result line starts with, before its JSON object, and the run's last line.
const RESULT_LINE: &str = "euc: phone {";
const DONE_LINE: &str = "euc: phone done";
/// The phases the page plays.
const PHASES: usize = 5;
/// How long the smoke may take. SwiftShader draws the town in seconds a frame.
const LIMIT_S: u64 = 900;
const POLL_MS: u64 = 2000;
/// The phone the smoke is dressed as, at one pixel a point to spare SwiftShader.
const PHONE: (u32, u32) = (390, 760);
const PHONE_AGENT: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36";

#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub out: PathBuf,
    pub smoke: Option<PathBuf>,
    pub serve: Option<(u16, Option<IpAddr>)>,
}

/// Reads `web-phone`'s arguments: the folder is `<target>/web-phone` unless named.
pub fn parse(args: &[String], target: &Path) -> Result<Args, String> {
    let mut out = target.join("web-phone");
    let (mut smoke, mut port, mut address) = (None, None, None);
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().ok_or("--out needs a folder")?.into(),
            "--smoke" => {
                let shot = args.next_if(|a| !a.starts_with('-')).map(PathBuf::from);
                smoke = Some(shot.unwrap_or_else(|| target.join("web-phone-smoke/results.png")));
            }
            "--serve" => {
                port = Some(match args.next_if(|a| !a.starts_with('-')) {
                    Some(p) => p.parse().map_err(|_| format!("--serve: not a port: {p}"))?,
                    None => DEFAULT_PORT,
                });
            }
            "--listen" => {
                let text = args.next().ok_or("--listen needs an address")?;
                let ip = text
                    .parse()
                    .map_err(|_| format!("not an address: {text}"))?;
                address = Some(ip);
            }
            other => return Err(format!("web-phone: unknown argument {other}\n{USAGE}")),
        }
    }
    if address.is_some() && port.is_none() {
        return Err(format!("--listen is a mode of --serve\n{USAGE}"));
    }
    Ok(Args {
        out,
        smoke,
        serve: port.map(|port| (port, address)),
    })
}

/// Puts the measurement's own page over the one `web::run` wrote.
pub fn write_page(engine: &Path, out: &Path) -> Result<(), String> {
    let (from, to) = (engine.join(PAGE), out.join("index.html"));
    fs::copy(&from, &to)
        .map(|_| ())
        .map_err(|err| format!("{}: {err}", from.display()))
}

/// The phases the page has timed.
fn results(lines: &[String]) -> Result<Vec<Value>, String> {
    lines
        .iter()
        .filter(|l| l.starts_with(RESULT_LINE))
        .map(|l| {
            let json = &l[RESULT_LINE.len() - 1..];
            serde_json::from_str(json).map_err(|err| format!("{l}: {err}"))
        })
        .collect()
}

/// Checks a finished run's lines: every phase timed, no validation error, and a phone that
/// chose the Phone preset for itself.
pub fn judge(lines: &[String]) -> Result<Vec<Value>, String> {
    let errors = validation_error_lines(lines);
    if !errors.is_empty() {
        return Err(errors.join("\n  "));
    }
    let results = results(lines)?;
    if results.len() != PHASES {
        return Err(format!("{} phases timed, not {PHASES}", results.len()));
    }
    for result in &results {
        if result["fps"].as_f64().is_none_or(|fps| fps <= 0.0) {
            return Err(format!("no frame rate in {result}"));
        }
        if result["chosen"] != "phone" {
            return Err(format!(
                "the page started at {}, not the Phone preset",
                result["chosen"]
            ));
        }
    }
    Ok(results)
}

/// Plays the page in `dir` once in headless Chromium as a phone, saving the results it shows at
/// `shot` and its console beside it.
pub fn smoke(dir: &Path, shot: &Path) -> Result<(), String> {
    let exe = crate::cdp::find_chromium().ok_or("no Chromium: set CHROME or install one")?;
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|err| format!("could not listen on loopback: {err}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let root = dir.to_path_buf();
    std::thread::spawn(move || listen(&listener, &root, false));
    let (width, height) = PHONE;
    let browser =
        crate::cdp::Browser::launch(&exe, (width, height + 200), PageGpu::WebGpu.switches())?;
    let mut page = browser.page()?;
    for domain in ["Runtime.enable", "Log.enable", "Page.enable"] {
        page.call(domain, json!({}))?;
    }
    page.call(
        "Emulation.setDeviceMetricsOverride",
        json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": true }),
    )?;
    page.call(
        "Emulation.setUserAgentOverride",
        json!({ "userAgent": PHONE_AGENT }),
    )?;
    page.call(
        "Emulation.setTouchEmulationEnabled",
        json!({ "enabled": true, "maxTouchPoints": 5 }),
    )?;
    page.call(
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{port}/") }),
    )?;
    evaluate(
        &mut page,
        "new Promise((ok) => { const go = () => { const b = document.getElementById('start'); b && document.readyState === 'complete' ? ok(b.click()) : setTimeout(go, 100); }; go(); })",
    )?;
    let started = Instant::now();
    let mut told = 0;
    let why = loop {
        let lines = console_lines(&page.events);
        for line in lines
            .iter()
            .filter(|l| l.starts_with("euc: phone "))
            .skip(told)
        {
            println!("web phone: {line} ({} s)", started.elapsed().as_secs());
            told += 1;
        }
        if lines.iter().any(|l| l == DONE_LINE) {
            break None;
        }
        if !page_errors(&page.events).is_empty() {
            break Some("the page logged errors".to_string());
        }
        if started.elapsed() > Duration::from_secs(LIMIT_S) {
            break Some(format!("the page did not finish within {LIMIT_S} s"));
        }
        evaluate(
            &mut page,
            &format!("new Promise((ok) => setTimeout(() => ok(0), {POLL_MS}))"),
        )?;
    };
    let lines = console_lines(&page.events);
    if let Some(parent) = shot.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    let console = shot.with_extension("log");
    fs::write(&console, lines.join("\n") + "\n")
        .map_err(|err| format!("{}: {err}", console.display()))?;
    let fail = |why: String| {
        let errors = page_errors(&page.events).join("\n  ");
        format!(
            "web phone failed: {why}\n  {errors}\n  console: {}",
            console.display()
        )
    };
    if let Some(why) = why {
        return Err(fail(why));
    }
    judge(&lines).map_err(fail)?;
    // The table the person reads: a row a phase.
    let rows = evaluate(&mut page, "document.querySelectorAll('#rows tr').length")?;
    if rows.as_u64() != Some(PHASES as u64) {
        return Err(format!("web phone failed: the page shows {rows} rows"));
    }
    let png = page.call("Page.captureScreenshot", json!({ "format": "png" }))?;
    let png = base64_decode(png["data"].as_str().unwrap_or_default())
        .ok_or("the screenshot was not base64")?;
    if is_flat(&png) {
        return Err("web phone failed: the results page is blank".into());
    }
    fs::write(shot, &png).map_err(|err| format!("{}: {err}", shot.display()))?;
    println!("web phone ok: {}", shot.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, String> {
        let list: Vec<String> = list.iter().map(ToString::to_string).collect();
        parse(&list, Path::new("t"))
    }

    #[test]
    fn arguments_name_the_folder_the_shot_and_the_address() {
        let plain = args(&[]).unwrap();
        assert_eq!(plain.out, Path::new("t/web-phone"));
        assert_eq!((plain.smoke, plain.serve), (None, None));
        let all = args(&[
            "--out", "d", "--smoke", "--serve", "81", "--listen", "0.0.0.0",
        ])
        .unwrap();
        assert_eq!(all.out, Path::new("d"));
        assert!(all.smoke.is_some());
        assert_eq!(all.serve, Some((81, Some(Ipv4Addr::UNSPECIFIED.into()))));
        assert!(args(&["--listen", "0.0.0.0"]).is_err());
        assert!(args(&["--what"]).is_err());
    }

    #[test]
    fn a_run_needs_every_phase_on_a_phone_that_chose_phone() {
        let line = |chosen: &str| {
            format!("euc: phone {{\"phase\":\"low\",\"fps\":31.5,\"chosen\":\"{chosen}\"}}")
        };
        let whole = vec![line("phone"); PHASES];
        assert_eq!(judge(&whole).unwrap().len(), PHASES);
        assert!(judge(&whole[1..]).unwrap_err().contains("4 phases"));
        let desktop = vec![line("high"); PHASES];
        assert!(judge(&desktop)
            .unwrap_err()
            .contains("not the Phone preset"));
    }

    /// The page names every phase the fixture plays, and loads the build beside it.
    #[test]
    fn the_page_knows_the_fixtures_phases() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/web_phone");
        let page = fs::read_to_string(root.join("page.html")).unwrap();
        let scene = fs::read_to_string(root.join("src/lib.rs")).unwrap();
        let list = scene.split("pub const PHASES").nth(1).unwrap();
        let list = list.split("];").next().unwrap();
        let names: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
        assert_eq!(names.len(), PHASES);
        for name in names {
            assert!(page.contains(&format!("\"{name}\":")), "{name}");
        }
        assert!(page.contains("./game.js") && page.contains("euc-canvas"));
    }
}
