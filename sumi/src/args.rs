use std::ffi::OsString;
use std::path::PathBuf;

pub const USAGE: &str = "\
sumi: a fast, uncomplicated paint program

Usage: sumi [OPTIONS] [IMAGE]

Options:
  --demo                 Open a generated 24 MP, 10-layer image instead of a blank canvas
  -h, --help             Print help
  -V, --version          Print version

Development:
  --bench-startup        Exit after the first frame is presented and print timings
  --bench-canvas         Pan and zoom the generated 24 MP image in a window and print
                         frame times, split into sampling, the UI and presenting
  --headless             With --bench-canvas, draw without a window (no presenting)
  --bench-brush          Paint a scripted stroke over the 10-layer image without a window
                         and print the time from each pointer move to a finished frame
  --bench-save           Write and read the 10-layer image in sumi's format, and write it
                         again after a stroke, as a hot-exit backup does
  --screenshot <PATH>    Render one frame without a window, save it as PNG, and exit
  --zoom <PERCENT>       With --screenshot, the zoom (default: fit)
  --size <WxH>           Frame size in physical pixels for --bench-canvas and the modes
                         without a window [default: 1920x1080]; given, also the
                         window's size
  --scale <FACTOR>       Scale factor for --bench-canvas and the modes without a window
                         [default: 1]";

#[derive(Debug, PartialEq)]
pub enum Mode {
    Window,
    Help,
    Version,
    Screenshot(PathBuf),
    BenchCanvas,
    BenchBrush,
    BenchSave,
}

#[derive(Debug, PartialEq)]
pub struct Args {
    pub mode: Mode,
    pub files: Vec<PathBuf>,
    pub demo: bool,
    pub bench_startup: bool,
    pub headless: bool,
    pub zoom: Option<f64>,
    pub size: (u32, u32),
    /// `--size` was given.
    pub sized: bool,
    pub scale: f32,
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let mut out = Args {
        mode: Mode::Window,
        files: Vec::new(),
        demo: false,
        bench_startup: false,
        headless: false,
        zoom: None,
        size: (1920, 1080),
        sized: false,
        scale: 1.0,
    };
    let mut args = args.into_iter();
    let mut only_files = false;
    while let Some(arg) = args.next() {
        let flag = if only_files { None } else { arg.to_str() };
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match flag {
            Some("-h" | "--help") => out.mode = Mode::Help,
            Some("-V" | "--version") => out.mode = Mode::Version,
            Some("--demo") => out.demo = true,
            Some("--bench-startup") => out.bench_startup = true,
            Some("--bench-canvas") => out.mode = Mode::BenchCanvas,
            Some("--bench-brush") => out.mode = Mode::BenchBrush,
            Some("--bench-save") => out.mode = Mode::BenchSave,
            Some("--headless") => out.headless = true,
            Some("--screenshot") => out.mode = Mode::Screenshot(value("--screenshot")?.into()),
            Some("--zoom") => {
                let v = value("--zoom")?;
                out.zoom = Some(
                    v.to_str()
                        .and_then(|s| s.trim_end_matches('%').parse::<f64>().ok())
                        .filter(|z| (1.0..=12800.0).contains(z))
                        .ok_or_else(|| format!("invalid --zoom {v:?}, expected a percentage"))?
                        / 100.0,
                );
            }
            Some("--size") => {
                let v = value("--size")?;
                out.size = parse_size(v.to_str().unwrap_or(""))
                    .ok_or_else(|| format!("invalid --size {v:?}, expected WxH like 1920x1080"))?;
                out.sized = true;
            }
            Some("--scale") => {
                let v = value("--scale")?;
                out.scale = v
                    .to_str()
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|s| (0.5..=8.0).contains(s))
                    .ok_or_else(|| {
                        format!("invalid --scale {v:?}, expected a number from 0.5 to 8")
                    })?;
            }
            Some("--") => only_files = true,
            Some(f) if f.starts_with('-') && f.len() > 1 => {
                return Err(format!("unknown option {f}"));
            }
            _ => out.files.push(arg.into()),
        }
    }
    Ok(out)
}

fn parse_size(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once(['x', 'X'])?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    ((1..=16384).contains(&w) && (1..=16384).contains(&h)).then_some((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Args, String> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn defaults() {
        let a = p(&[]).unwrap();
        assert_eq!(a.mode, Mode::Window);
        assert_eq!(a.size, (1920, 1080));
        assert!(!a.demo && a.files.is_empty());
    }

    #[test]
    fn flags() {
        let a = p(&[
            "--bench-canvas",
            "--size",
            "3840x2160",
            "--scale",
            "2",
            "--headless",
        ])
        .unwrap();
        assert_eq!(a.mode, Mode::BenchCanvas);
        assert_eq!((a.size, a.scale, a.headless), ((3840, 2160), 2.0, true));
        let a = p(&["--screenshot", "a.png", "--zoom", "400%"]).unwrap();
        assert_eq!(a.mode, Mode::Screenshot("a.png".into()));
        assert_eq!(a.zoom, Some(4.0));
    }

    #[test]
    fn errors() {
        assert!(p(&["--size", "big"]).is_err());
        assert!(p(&["--scale"]).is_err());
        assert!(p(&["--zoom", "0"]).is_err());
        assert!(p(&["--nope"]).is_err());
    }
}
