//! The command-line flags any game's window takes.

use std::path::PathBuf;

use crate::client::ClientDesc;

/// What `--help` says about the flags [`ClientArgs::take`] reads.
pub const CLIENT_USAGE: &str = "[--size WxH] [--silent] [--shot PATH]";

/// The window's flags: `--size WxH` opens a window of that size instead of the player's display
/// settings, `--silent` plays no sound, and `--shot PATH` asks for one settled screenshot drawn
/// offscreen and saved to `PATH`, after which the game quits. What the shot shows is the
/// game's to decide; [`crate::EmptyScene`] shows its scene.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientArgs {
    pub size: Option<(u32, u32)>,
    pub silent: bool,
    pub shot: Option<PathBuf>,
}

impl ClientArgs {
    /// Takes the window's flags out of `args` and returns them with the rest, in order.
    pub fn take(args: impl IntoIterator<Item = String>) -> Result<(Self, Vec<String>), String> {
        let mut out = Self::default();
        let mut rest = Vec::new();
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
            match arg.as_str() {
                "--silent" => out.silent = true,
                "--shot" => out.shot = Some(PathBuf::from(value("--shot")?)),
                "--size" => out.size = Some(parse_size(&value("--size")?)?),
                _ => rest.push(arg),
            }
        }
        Ok((out, rest))
    }

    /// Sets `desc` up for these flags: the size keeps the window at it, silent turns sound
    /// off, and a shot draws offscreen at the size (or 1280 by 720) without the player's
    /// settings.
    pub fn apply(&self, desc: &mut ClientDesc) {
        if let Some((width, height)) = self.size {
            desc.width = width;
            desc.height = height;
            desc.display = false;
        }
        desc.silent |= self.silent;
        if self.shot.is_some() {
            desc.offscreen = true;
            desc.display = false;
        }
    }
}

/// `1920x1080` as a size.
pub fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text.split_once('x').ok_or("--size is WIDTHxHEIGHT")?;
    let w: u32 = w.parse().map_err(|e| format!("--size: {e}"))?;
    let h: u32 = h.parse().map_err(|e| format!("--size: {e}"))?;
    if w == 0 || h == 0 {
        return Err("--size needs a width and height above 0".into());
    }
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_window_flags_come_out_and_the_rest_stay_in_order() {
        let (args, rest) = ClientArgs::take(strings(&[
            "--round", "2", "--size", "640x360", "--silent", "--shot", "a.png", "--x",
        ]))
        .unwrap();
        assert_eq!(args.size, Some((640, 360)));
        assert!(args.silent);
        assert_eq!(args.shot, Some(PathBuf::from("a.png")));
        assert_eq!(rest, strings(&["--round", "2", "--x"]));
        let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
        args.apply(&mut desc);
        assert_eq!((desc.width, desc.height), (640, 360));
        assert!(desc.silent && desc.offscreen && !desc.display);
        // No flags keep the player's display settings and sound.
        let (none, rest) = ClientArgs::take(Vec::new()).unwrap();
        let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
        none.apply(&mut desc);
        assert!(rest.is_empty() && desc.display && !desc.offscreen && !desc.silent);
    }

    #[test]
    fn bad_sizes_say_what_is_wrong() {
        assert!(ClientArgs::take(strings(&["--size"])).is_err());
        assert!(parse_size("640").unwrap_err().contains("WIDTHxHEIGHT"));
        assert!(parse_size("0x10").is_err());
        assert!(parse_size("axb").is_err());
        assert_eq!(parse_size("1920x1080"), Ok((1920, 1080)));
    }
}
