//! `cargo xtask ui-test`: drives the real app through X11 and checks what it saves.
//!
//! Run it on an X server without a window manager, normally Xvfb:
//!
//!     env -u WAYLAND_DISPLAY xvfb-run -a -s "-screen 0 1920x1080x24" cargo xtask ui-test
//!
//! It opens a white PNG, paints on it with XTest (synthetic input the server can't tell
//! from a real mouse and keyboard), saves with Ctrl+S after each step, and checks the
//! pixels of the file on disk. Positions assume scale 1 and the default 1280×800 window.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

use sumi_codec::{EncodeOptions, Format, Limits};
use sumi_image::{Metadata, Px, TileGrid};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;

const RETURN: u32 = 0xff0d;
const SHIFT: u32 = 0xffe1;
const CONTROL: u32 = 0xffe3;
const TAB: u32 = 0xff09;

struct Driver {
    conn: RustConnection,
    root: Window,
    #[allow(dead_code)]
    window: Window,
    origin: (i16, i16),
    /// keysym → (keycode, needs shift)
    keys: Vec<(u32, u8, bool)>,
}

impl Driver {
    /// A driver for `window`, whose top-left corner is at `origin` on the root window.
    fn new(
        conn: RustConnection,
        root: Window,
        window: Window,
        origin: (i16, i16),
    ) -> Result<Self, String> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?;
        let per = map.keysyms_per_keycode as usize;
        let mut keys = Vec::new();
        for (i, syms) in map.keysyms.chunks(per).enumerate() {
            for (level, &sym) in syms.iter().take(2).enumerate() {
                if sym != 0 && !keys.iter().any(|k: &(u32, u8, bool)| k.0 == sym) {
                    keys.push((sym, min + i as u8, level == 1));
                }
            }
        }
        Ok(Self {
            conn,
            root,
            window,
            origin,
            keys,
        })
    }

    fn sync(&self) -> Result<(), String> {
        self.conn.sync().map_err(|e| e.to_string())
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<(), String> {
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, x, y, 0)
            .map_err(|e| e.to_string())?;
        self.sync()?;
        sleep(Duration::from_millis(15));
        Ok(())
    }

    fn keycode(&self, keysym: u32) -> Result<(u8, bool), String> {
        self.keys
            .iter()
            .find(|k| k.0 == keysym)
            .map(|k| (k.1, k.2))
            .ok_or_else(|| format!("no key for keysym {keysym:#x}"))
    }

    /// Presses `keysym` with modifiers held.
    fn key(&self, mods: &[u32], keysym: u32) -> Result<(), String> {
        let (code, shift) = self.keycode(keysym)?;
        let mut held: Vec<u8> = mods
            .iter()
            .map(|&m| self.keycode(m).map(|k| k.0))
            .collect::<Result<_, _>>()?;
        if shift && !mods.contains(&SHIFT) {
            held.push(self.keycode(SHIFT)?.0);
        }
        for &m in &held {
            self.fake(KEY_PRESS, m, 0, 0)?;
        }
        self.fake(KEY_PRESS, code, 0, 0)?;
        self.fake(KEY_RELEASE, code, 0, 0)?;
        for &m in held.iter().rev() {
            self.fake(KEY_RELEASE, m, 0, 0)?;
        }
        Ok(())
    }

    fn ctrl(&self, c: char) -> Result<(), String> {
        self.key(&[CONTROL], c as u32)
    }

    fn type_text(&self, s: &str) -> Result<(), String> {
        for c in s.chars() {
            self.key(&[], c as u32)?;
        }
        Ok(())
    }

    /// Clicks at a point of the window.
    fn click_at(&self, x: i16, y: i16) -> Result<(), String> {
        let (x, y) = (self.origin.0 + x, self.origin.1 + y);
        self.fake(MOTION, 0, x, y)?;
        self.fake(BUTTON_PRESS, 1, x, y)?;
        self.fake(BUTTON_RELEASE, 1, x, y)
    }
}

impl Driver {
    /// Moves to a point of the window.
    fn move_to(&self, x: i16, y: i16) -> Result<(), String> {
        self.fake(MOTION, 0, self.origin.0 + x, self.origin.1 + y)
    }

    /// Presses `button` at a point of the window, drags through `path`, and releases.
    fn drag(&self, button: u8, from: (i16, i16), path: &[(i16, i16)]) -> Result<(), String> {
        let at = |p: (i16, i16)| (self.origin.0 + p.0, self.origin.1 + p.1);
        let (x, y) = at(from);
        self.fake(MOTION, 0, x, y)?;
        self.fake(BUTTON_PRESS, button, x, y)?;
        let mut last = (x, y);
        for &p in path {
            last = at(p);
            self.fake(MOTION, 0, last.0, last.1)?;
        }
        self.fake(BUTTON_RELEASE, button, last.0, last.1)
    }
}

/// Finds the top-level window whose title mentions `name`.
fn find_window(conn: &RustConnection, root: Window, name: &str) -> Option<Window> {
    let tree = conn.query_tree(root).ok()?.reply().ok()?;
    tree.children.into_iter().find(|&w| {
        conn.get_property(false, w, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|p| String::from_utf8_lossy(&p.value).contains(name))
    })
}

/// Waits up to 10 s for a window whose title mentions `name`.
fn wait_window(conn: &RustConnection, root: Window, name: &str) -> Option<Window> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(w) = find_window(conn, root, name) {
            return Some(w);
        }
        if Instant::now() > deadline {
            return None;
        }
        sleep(Duration::from_millis(50));
    }
}

/// Waits up to 3 s for a process to exit; returns whether it did.
fn exits(child: &mut Child) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if child.try_wait().ok().flatten().is_some() {
            return true;
        }
        sleep(Duration::from_millis(50));
    }
    false
}

struct App(Child);

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Layout at scale 1 in a 1280×800 window: the tabs and options bar above, the toolbox
/// on the left, the status bar below, and where a 400×300 image opens (at 100%, centered).
const TABS: i16 = 34;
const OPTIONS: i16 = 38;
const TOOLBOX: i16 = 76;
const STATUS: i16 = 26;
const W: i16 = 1280;
const H: i16 = 800;
const IMAGE: (u32, u32) = (400, 300);
/// The toolbox: two columns of 29-pixel buttons, 19 tools in 10 rows.
const TOOLS_END: i16 = TABS + OPTIONS + 6 + 10 * (29 + 4);
const PRIMARY: (i16, i16) = (19 + 13, TOOLS_END + 10 + 13);

/// Where image pixel (`x`, `y`) is in the window.
fn at(x: i16, y: i16) -> (i16, i16) {
    let area_w = W - TOOLBOX;
    let area_h = H - TABS - OPTIONS - STATUS;
    let left = TOOLBOX + (area_w - IMAGE.0 as i16) / 2;
    let top = TABS + OPTIONS + (area_h - IMAGE.1 as i16) / 2;
    (left + x, top + y)
}

/// Where palette color `i` is in the toolbox (two columns of 18 px swatches).
fn palette(i: i16) -> (i16, i16) {
    let top = TOOLS_END + 10 + 26 + 12 + 14;
    (19 + (i % 2) * 20 + 9, top + (i / 2) * 20 + 9)
}

/// Launches sumi on `args` with its own settings and session, and waits for a window
/// whose title mentions `title`.
fn launch(
    exe: &Path,
    dir: &Path,
    args: &[&Path],
    conn: &RustConnection,
    root: Window,
    title: &str,
) -> Result<(App, Driver), String> {
    let app = App(Command::new(exe)
        .args(args)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .spawn()
        .map_err(|e| format!("launching {}: {e}", exe.display()))?);
    let window = wait_window(conn, root, title).ok_or("the window didn't appear")?;
    sleep(Duration::from_millis(300));
    conn.set_input_focus(x11rb::protocol::xproto::InputFocus::PARENT, window, 0u32)
        .map_err(|e| e.to_string())?;
    let origin = conn
        .translate_coordinates(window, root, 0, 0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    let (conn2, _) = x11rb::connect(None).map_err(|e| format!("no X server: {e}"))?;
    let d = Driver::new(conn2, root, window, (origin.dst_x, origin.dst_y))?;
    Ok((app, d))
}

pub fn run(exe: &Path) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("sumi-ui-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file: PathBuf = dir.join("ui-test.png");
    let white = TileGrid::filled(IMAGE.0, IMAGE.1, Px::WHITE);
    let bytes = sumi_codec::encode(
        &white,
        &Metadata::default(),
        Format::Png,
        &EncodeOptions::default(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;

    let (conn, screen) = x11rb::connect(None).map_err(|e| format!("no X server: {e}"))?;
    let root = conn.setup().roots[screen].root;
    let (mut app, d) = launch(exe, &dir, &[&file], &conn, root, "ui-test.png")?;

    let mut failures = 0;
    // The file on disk once its modification time moves past `after`, decoded.
    let saved = |after: std::time::SystemTime| -> Option<TileGrid> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let fresh = std::fs::metadata(&file)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t > after);
            if fresh
                && let Ok(bytes) = std::fs::read(&file)
                && let Ok(img) = sumi_codec::decode(&bytes, Limits::default())
            {
                return Some(img.document.layer(0).tiles.clone());
            }
            sleep(Duration::from_millis(50));
        }
        None
    };
    let mut check = |name: &str, ok: Option<bool>| match ok {
        Some(true) => println!("  ✓ {name}"),
        Some(false) => {
            failures += 1;
            println!("  ✗ {name}");
        }
        None => {
            failures += 1;
            println!("  ✗ {name} (nothing saved)");
        }
    };
    let save = |d: &Driver| -> Result<std::time::SystemTime, String> {
        let before = std::time::SystemTime::now();
        sleep(Duration::from_millis(20));
        d.ctrl('s')?;
        Ok(before)
    };
    let px = |img: &TileGrid, x: i64, y: i64| img.pixel(x, y);
    let red = Px::opaque(0xED1C24);
    let green = Px::opaque(0x00FF00);

    println!("sumi UI test ({})", file.display());

    // The pencil: one aliased pixel line.
    d.key(&[], 'p' as u32)?;
    d.drag(1, at(10, 10), &[at(40, 10), at(70, 10), at(100, 10)])?;
    let t = save(&d)?;
    check(
        "a pencil line, saved with Ctrl+S",
        saved(t).map(|img| {
            (10..=100).all(|x| px(&img, x, 10) == Px::BLACK)
                && px(&img, 50, 11) == Px::WHITE
                && px(&img, 50, 9) == Px::WHITE
        }),
    );

    // Shift+click: a straight line from where the last one ended.
    {
        let (x, y) = at(100, 80);
        let shift = d.keycode(SHIFT)?.0;
        d.fake(KEY_PRESS, shift, 0, 0)?;
        d.click_at(x, y)?;
        d.fake(KEY_RELEASE, shift, 0, 0)?;
    }
    let t = save(&d)?;
    check(
        "Shift+click draws a straight line from the last point",
        saved(t).map(|img| px(&img, 100, 45) == Px::BLACK),
    );

    // The brush in a palette color.
    d.key(&[], 'b' as u32)?;
    let (rx, ry) = palette(6);
    d.click_at(rx, ry)?;
    d.drag(1, at(150, 150), &[at(180, 150), at(210, 150), at(250, 150)])?;
    let t = save(&d)?;
    check(
        "a brush stroke in the palette's red",
        saved(t).map(|img| px(&img, 200, 150) == red && px(&img, 200, 170) == Px::WHITE),
    );

    // Undo takes the stroke away; redo brings it back.
    d.ctrl('z')?;
    let t = save(&d)?;
    check(
        "Ctrl+Z undoes the stroke",
        saved(t).map(|img| px(&img, 200, 150) == Px::WHITE && px(&img, 50, 10) == Px::BLACK),
    );
    d.key(&[CONTROL], 'y' as u32)?;
    let t = save(&d)?;
    check(
        "Ctrl+Y redoes it",
        saved(t).map(|img| px(&img, 200, 150) == red),
    );

    // X swaps the colors: the left button paints with the primary color (now white, over
    // the red stroke), the right with the secondary (now red).
    d.key(&[], 'x' as u32)?;
    d.drag(1, at(150, 150), &[at(250, 150)])?;
    d.drag(3, at(300, 250), &[at(350, 250)])?;
    let t = save(&d)?;
    check(
        "X swaps the colors; the right button paints the secondary",
        saved(t).map(|img| px(&img, 200, 150) == Px::WHITE && px(&img, 320, 250) == red),
    );
    d.key(&[], 'x' as u32)?;

    // The eraser makes transparent pixels, which PNG keeps.
    d.key(&[], 'e' as u32)?;
    d.drag(1, at(300, 50), &[at(350, 50)])?;
    let t = save(&d)?;
    check(
        "the eraser leaves transparency",
        saved(t).map(|img| px(&img, 320, 50) == Px::TRANSPARENT && px(&img, 320, 80) == Px::WHITE),
    );

    // The color dialog: type a hex color, Enter, paint with it.
    d.key(&[], 'b' as u32)?;
    d.click_at(PRIMARY.0, PRIMARY.1)?;
    sleep(Duration::from_millis(100));
    d.key(&[], TAB)?;
    d.key(&[CONTROL], 'a' as u32)?;
    d.type_text("00ff00")?;
    d.key(&[], RETURN)?;
    d.drag(1, at(150, 200), &[at(250, 200)])?;
    let t = save(&d)?;
    check(
        "a color typed in the color dialog",
        saved(t).map(|img| px(&img, 200, 200) == Px::opaque(0x00FF00)),
    );

    // A rectangle selection clips the brush, and Delete erases what's selected.
    d.key(&[], 's' as u32)?;
    d.drag(1, at(20, 220), &[at(60, 260), at(80, 290)])?;
    d.key(&[], 'b' as u32)?;
    d.drag(1, at(10, 250), &[at(50, 250), at(120, 250)])?;
    let t = save(&d)?;
    check(
        "a rectangle selection clips the brush",
        saved(t).map(|img| {
            px(&img, 50, 250) == Px::opaque(0x00FF00) && px(&img, 100, 250) == Px::WHITE
        }),
    );
    d.key(&[], 0xffff)?; // Delete
    let t = save(&d)?;
    check(
        "Delete erases the selection",
        saved(t).map(|img| px(&img, 50, 250) == Px::TRANSPARENT && px(&img, 100, 250) == Px::WHITE),
    );
    d.ctrl('d')?;

    // The fill: a closed pencil square (in the dialog's green), filled inside only.
    d.key(&[], 'p' as u32)?;
    d.drag(
        1,
        at(200, 20),
        &[at(240, 20), at(240, 40), at(200, 40), at(200, 20)],
    )?;
    d.key(&[], 'f' as u32)?;
    let (rx, ry) = palette(6);
    d.click_at(rx, ry)?;
    d.click_at(at(220, 30).0, at(220, 30).1)?;
    sleep(Duration::from_millis(200));
    let t = save(&d)?;
    check(
        "the fill fills inside a closed outline only",
        saved(t).map(|img| {
            px(&img, 220, 30) == red && px(&img, 250, 30) == Px::WHITE && px(&img, 200, 30) == green
        }),
    );

    // The magic wand selects the red square; Backspace fills it with the primary color.
    d.key(&[], 'm' as u32)?;
    d.click_at(at(220, 30).0, at(220, 30).1)?;
    sleep(Duration::from_millis(200));
    let (bx, by) = palette(14);
    d.click_at(bx, by)?;
    d.key(&[], 0xff08)?; // Backspace
    let t = save(&d)?;
    let blue = Px::opaque(0x00A2E8);
    check(
        "the magic wand selects a region; Backspace fills it",
        saved(t).map(|img| {
            px(&img, 220, 30) == blue
                && px(&img, 250, 30) == Px::WHITE
                && px(&img, 200, 30) == green
        }),
    );
    d.ctrl('d')?;

    // A rectangle shape, filled, committed with Enter.
    d.key(&[], 'r' as u32)?;
    d.drag(1, at(300, 120), &[at(330, 140), at(360, 160)])?;
    d.key(&[], RETURN)?;
    let t = save(&d)?;
    check(
        "a rectangle shape drawn and committed",
        saved(t).map(|img| px(&img, 300, 140) == blue && px(&img, 330, 140) == Px::WHITE),
    );

    // Move the arrow tip after the first drag, then commit the shaft and both wings.
    d.key(&[], 'a' as u32)?;
    d.drag(1, at(275, 200), &[at(340, 200)])?;
    d.drag(1, at(340, 200), &[at(365, 200)])?;
    d.key(&[], RETURN)?;
    let t = save(&d)?;
    check(
        "the arrowhead follows the edited endpoint",
        saved(t).map(|img| {
            px(&img, 300, 200) == blue
                && px(&img, 355, 195) == blue
                && px(&img, 355, 205) == blue
                && px(&img, 330, 195) == Px::WHITE
        }),
    );

    // Copy a selection, paste it, drag it somewhere else.
    d.key(&[], 's' as u32)?;
    d.drag(1, at(195, 15), &[at(245, 45)])?;
    d.ctrl('c')?;
    d.ctrl('v')?;
    sleep(Duration::from_millis(100));
    // The paste is at the image's top left (all of it is in view), and moves.
    d.drag(1, at(10, 10), &[at(50, 100), at(110, 160)])?;
    d.key(&[], RETURN)?;
    let t = save(&d)?;
    check(
        "copy, paste and move the pasted pixels",
        saved(t).map(|img| px(&img, 100 + 25, 150 + 15) == blue && px(&img, 220, 30) == blue),
    );
    d.ctrl('d')?;

    // Text: typed, then Escape commits it.
    d.key(&[], 't' as u32)?;
    d.click_at(at(20, 100).0, at(20, 100).1)?;
    d.type_text("MM")?;
    d.key(&[], 0xff1b)?;
    let t = save(&d)?;
    check(
        "text typed with the text tool",
        saved(t).map(|img| (100..140).any(|y| (20..60).any(|x| px(&img, x, y) == blue))),
    );

    // A second tab, then back.
    d.ctrl('n')?;
    sleep(Duration::from_millis(100));
    d.key(&[CONTROL], 'w' as u32)?;
    sleep(Duration::from_millis(100));

    // Hot exit: a change left unsaved, quitting doesn't ask, and it's back next time.
    d.key(&[], 'p' as u32)?;
    d.drag(1, at(10, 290), &[at(100, 290)])?;
    let before = std::fs::read(&file).map_err(|e| e.to_string())?;
    d.ctrl('q')?;
    let quit = exits(&mut app.0);
    let after = std::fs::read(&file).map_err(|e| e.to_string())?;
    check(
        "quitting with unsaved changes doesn't ask (hot exit)",
        Some(quit && before == after),
    );
    drop(app);
    let (app2, d2) = launch(exe, &dir, &[], &conn, root, "ui-test.png")?;
    let t = save(&d2)?;
    check(
        "the unsaved change is back after quitting",
        saved(t).map(|img| px(&img, 50, 290) == blue),
    );

    // Make the canvas wider and shorter in a single edit with the default top-left anchor.
    d2.key(&[CONTROL, SHIFT], 'r' as u32)?;
    d2.type_text("460")?;
    d2.key(&[], TAB)?;
    d2.type_text("280")?;
    d2.key(&[], RETURN)?;
    wait_window(&conn, root, "ui-test.png*").ok_or("the canvas resize didn't finish")?;
    let resized = |img: TileGrid| {
        (img.width(), img.height()) == (460, 280)
            && px(&img, 50, 10) == Px::BLACK
            && px(&img, 399, 279) == Px::WHITE
            && px(&img, 400, 279) == Px::TRANSPARENT
    };
    let t = save(&d2)?;
    check(
        "resizing crops height and adds transparent width",
        saved(t).map(resized),
    );
    d2.ctrl('z')?;
    let t = save(&d2)?;
    check(
        "undo restores the canvas size and cropped pixels",
        saved(t).map(|img| (img.width(), img.height()) == IMAGE && px(&img, 50, 290) == blue),
    );
    d2.ctrl('y')?;
    let t = save(&d2)?;
    check("redo restores the resized canvas", saved(t).map(resized));
    d2.ctrl('c')?;
    d2.click_at(W - 78, TABS / 2)?;
    check(
        "New from Clipboard opens an unsaved image",
        Some(wait_window(&conn, root, "Untitled*").is_some()),
    );
    let _ = d.move_to(0, 0);
    drop(app2);

    let _ = std::fs::remove_dir_all(&dir);
    if failures > 0 {
        return Err(format!("{failures} UI checks failed"));
    }
    println!("all UI checks passed");
    Ok(())
}
