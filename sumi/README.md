# sumi (the application)

The binary: it wires the library crates together. It holds the open images in tabs, each with its history and composite, routes input to the tools and the chrome, paints, selects, opens and saves files on workers, keeps the session for hot exit, and draws only what changed.

Dependencies: every sumi library crate; fude's `fude-kit`, `fude-platform` (with images on the clipboard), `fude-render`, `fude-text`, `fude-editor` and `fude-buffer` (the text tool); `toml` for the settings and session.

## Command line

```
sumi [OPTIONS] [IMAGE]...
  --demo        open a generated 24 MP, 10-layer image
```

- **Images** given open in tabs (sumi's format, PNG or JPEG), after the session's. Without any, the images of the last session come back; with none of those either, a blank canvas 1920×1080 and white, as in MS Paint: all uniform tiles, so it holds no pixel memory.
- **Development flags:** `--bench-startup`, `--bench-canvas` (with `--headless`), `--bench-brush`, `--bench-save`, `--screenshot <PATH>` (with `--zoom <PERCENT>`), sized by `--size WxH` and `--scale`. `--size` also sizes the window when given. See [xtask](../xtask/README.md) for the benchmarks built on them, and `sumi --help` for the full list.

## The window

Image tabs along the top, the tool options bar under them, the toolbox on the left, the canvas, and the status bar (the pixel under the pointer, messages, the image's size and the zoom), in fude's Sumi and Washi themes following the OS's light or dark appearance ([sumi-ui](../crates/sumi-ui/README.md#the-chrome)).

| | Keys (Cmd instead of Ctrl on macOS) |
|---|---|
| Select | S rectangle, ellipse, lasso (again for the next); M magic wand; V move pixels, move selection (again for the other); Ctrl+A all, Ctrl+D none, Ctrl+I invert; Ctrl+drag adds, Alt+drag subtracts, both intersect |
| Paint | P pencil, B brush, E eraser, F fill, K color picker; [ and ] brush size; Shift+click draws a straight line from where the last stroke ended; Escape abandons a stroke |
| Shapes, text | L line, A arrow, R rectangle (again for rounded), O ellipse, T text; Enter commits, Escape cancels a shape or finishes text |
| Colors | The left button uses the primary color, the right the secondary; X swaps them; click a swatch to edit it |
| Selection | Delete erases it, Backspace fills it with the primary color |
| Edit | Ctrl+Z undo, Ctrl+Y or Ctrl+Shift+Z redo; Ctrl+C copy (Ctrl+Shift+C the whole image's pixels), Ctrl+X cut, Ctrl+V paste |
| New from Clipboard | Click **New from Clipboard** beside the tabs or press Ctrl+Shift+V to open a copied image at its original size, including transparency. |
| Files and tabs | Ctrl+N new, Ctrl+O open, Ctrl+S save, Ctrl+Shift+S save as, Ctrl+W close, Ctrl+Tab / Ctrl+Shift+Tab switch, Ctrl+Q quit; drop a file on the window to open it |
| Canvas size | Click **Resize Canvas…** in the status bar or press Ctrl+Shift+R. Enter the width and height in pixels and choose an anchor. |
| Pan | The wheel (Shift for sideways), a trackpad, the middle button, Space and drag, or H, the pan tool |
| Zoom | Ctrl+wheel or a pinch at the pointer, Ctrl+= / Ctrl+- in steps, Ctrl+0 to fit, Ctrl+1 for 100%; Z, the zoom tool (right click or Alt to zoom out) |

## Painting

`paint.rs` runs a stroke of the pencil, brush or eraser from pointer down to up, with [sumi-brush](../crates/sumi-brush/README.md)'s stroke:

1. Pointer down takes a working copy of the document (O(1)) and starts the stroke on the current layer, unless it's locked or hidden (the status bar says so).
2. Each move paints up to the pointer; the tiles it dirtied are merged into the working copy's layer (copy-on-write), and the composite cache recomposites just those tiles, with their mips. Their rectangles on screen are the frame's damage.
3. Pointer up pushes the working copy as one history entry, named for the tool. Escape instead puts the composite back; history never saw it.

The brush and eraser show their outline at the pointer (dark and light rings, so it shows on any color), at the brush's size on screen.

## Selections and moving pixels

`select.rs`: dragging a rectangle, ellipse or lasso shows its outline as it goes and, on release, combines it with the selection there is (replace, add, subtract or intersect: the options bar's mode, or Ctrl, Alt or both held). A click without a drag deselects. Every selection change is a history entry. The outline is drawn dashed dark and light from the selection's traced edges ([sumi-image](../crates/sumi-image/README.md#selections)), kept until the selection changes. It doesn't march: moving ants would cost CPU whenever something is selected, and sumi uses none while idle.

`floating.rs`: Move Selected Pixels lifts what's selected out of the current layer and moves it by whole pixels; the layer underneath is kept as it was, so moving again never loses what the pixels passed over. Each drag is one history entry, and the pixels stay floating while the image is at the version the last move made: any other edit, undo included, leaves them where they are. Move Selection moves only the outline. Paste makes a floating selection at the top left of what's in view and picks Move Selected Pixels.

The **magic wand** and the **fill** run on a worker (`jobs.rs`) over a snapshot ([sumi-ops](../crates/sumi-ops/README.md#flood-fill)); a newer click cancels an older one, and a result for a version the image has moved past is dropped. The **color picker** samples the layer or the image, one pixel or a 3×3 or 5×5 average.

## Shapes and text

A shape (`shapes.rs`) or a text box (`text.rs`) stays live until it's committed, as in MS Paint: it previews through a working copy of the document like a stroke, and becomes one history entry when you press Enter (text: Escape), click away from it, switch tools, make another edit, or save.

- **Shapes:** drag out a line, arrow, rectangle, rounded rectangle or ellipse, then drag its handles (the ends of a line or arrow, the corners and edges of a box) or the shape itself. Changing the width, what's drawn or the colors while it's live redraws it. The outline is the primary color, the inside the secondary (the right button swaps them). Rasterized by [sumi-brush](../crates/sumi-brush/README.md#shapes), clipped by the selection.
- **Text:** click to place a box and type. The text is a fude-editor editor, so IME, selection, word motions, undo and the clipboard work as in every fude text field; Enter starts a new line; clicking inside the box moves the caret. It's drawn with fude-text in the bundled JetBrains Mono (regular or bold), so its layout is monospace and the editor's own layout places the caret; choosing fonts is a later goal. Color glyphs from fallback fonts keep their colors.

## Resizing the canvas

The anchor marks the part of the artwork that stays fixed. It starts at the top left. Growing the canvas adds transparent pixels to every layer. Shrinking it crops the layers and selection together. Undo restores the previous size and any cropped pixels.

## Drawing only what changed

Everything that changes the screen adds its rectangle to the frame's damage: the tiles a stroke touched, the status bar when the pointer moves to another pixel, the outline's old and new places, a hovered button. A view change (pan, zoom) damages the whole canvas; a dialog, everything.

Each frame draws only the damage: the presenter samples those rectangles, and the UI's draw list (built whole, it's small) is rasterized clipped to them. fude-platform says how many frames old the buffer's contents are, so the damage of the frames in between is added back; an unknown buffer is drawn whole. The platform then presents only the damage. A stroke on a 4K screen redraws about 15,000 pixels a frame instead of 8 million ([xtask](../xtask/README.md#brush-benchmark)).

## Tabs

Each open image is a tab with its own view, history and floating pixels. The one in view lives in the app's fields; the others are parked in a list and swapped in when switching (`app.rs`, `Tab`), which keeps the rest of the code about "the image". Opening an image replaces a new, untouched one in view, and otherwise opens a tab. Closing the last tab leaves a blank canvas.

## Files

`files.rs`: opening decodes on a worker thread, which wakes the window when it's done. Saving encodes a snapshot of the document (the image can keep changing) on a worker and writes it atomically: into a temporary file beside the target, flushed to disk, renamed over it, keeping the old file's permissions. A crash leaves the old file or the new one, never half of one.

- **sumi's format** (`.sumi`) keeps every layer, the selection and the metadata ([sumi-codec](../crates/sumi-codec/README.md#sumis-format)). Each image keeps a cache of compressed tiles, so saving again compresses only what changed.
- **Saving to a format that loses something says so first:** PNG and JPEG hold one layer (the file gets them flattened; the open image keeps its layers), and JPEG has no transparency (transparent pixels go over the secondary color).
- **Unsaved changes:** a blank image counts once edited, a clipboard image immediately, and an opened image once it differs from what was opened or last saved. The tab and the title show them. With hot exit off, quitting and closing a tab ask ("Save changes?": Save, Don't Save, Cancel), and Save carries on once the file is written.

## Hot exit and the session

`hot_exit.rs` and `session.rs`, as fude does it: two seconds after anything changes, a worker backs up each image whose unsaved changes aren't backed up yet, in sumi's format (`backups/` in the state directory), then writes `session.toml` (the tabs: names, paths, formats, backups) and deletes the backups it no longer names. Both go to a temporary file renamed into place; neither is fsynced, since a killed process loses nothing the OS already has.

- **Incremental:** a backup reuses the compressed tiles of the image's last save or backup, so a stroke on a 24 MP image compresses a few tiles: 24 ms to write the 10-layer benchmark document again after a stroke, against 94 ms the first time.
- **Quitting never asks:** it writes what's due at once and exits. If that fails, it asks about unsaved changes as without hot exit. The next launch restores every tab, unsaved changes included (still unsaved, until saved).
- **A crash** loses at most the last two seconds.
- **One session:** only the process holding `instance.lock` in the state directory keeps one (the OS releases the lock however the process ends); a second sumi runs without a session. `--bench-startup` and `--demo` don't touch it.
- A damaged `session.toml` is set aside, and every backup comes back as a recovered image.

| | Settings | Session and backups |
|---|---|---|
| Linux, BSD | `$XDG_CONFIG_HOME/sumi` (`~/.config/sumi`) | `$XDG_STATE_HOME/sumi` (`~/.local/state/sumi`) |
| macOS | `~/Library/Application Support/sumi` | the same folder |
| Windows | `%APPDATA%\sumi` | `%LOCALAPPDATA%\sumi` |

## Settings

`sumi.toml` (`config.rs`), read at launch: `hot_exit` (default `true`) and `history_mb`, the history budget (default 1024). Unknown keys and bad values are reported in the status bar. Opening the settings from the app comes later.

## Fault isolation

Event handling, drawing and building the accessibility tree run inside `catch_unwind` (`main.rs`), as in fude: a bug costs an error message or a frame, not the image. The release profile keeps `panic = "unwind"` for this.

## Accessibility

The window's tree has the tabs (a tab list), the options bar, the toolbox, the canvas (an image, named for the document, its size and the current tool), the status bar (messages read out), and the active dialog or prompt. The Resize Canvas dialog exposes both dimensions, nine anchor positions, and the Resize and Cancel buttons.

## Modules

| File | |
|---|---|
| `main.rs` | Startup, the window, fault isolation, the modes without a window |
| `args.rs` | The command line |
| `app.rs` | The application: tabs, layout, input, the tools' pointer handling, prompts, damage, drawing |
| `tools.rs` | The tools, their settings and options |
| `paint.rs` | A stroke from pointer down to up |
| `select.rs` | Dragging out selections; the outline |
| `floating.rs` | Floating selections: moving pixels, pastes |
| `shapes.rs` | A live shape and its handles |
| `text.rs` | A live text box |
| `jobs.rs` | The fill and magic wand on workers |
| `files.rs` | The open image, opening and saving on workers, atomic writes |
| `hot_exit.rs` | When to write the session, backups, restoring |
| `session.rs` | The session and backup files |
| `config.rs` | Settings, the state directory, the session lock |
| `bench_canvas.rs` | `--bench-canvas`: the phase 0 go/no-go |
| `bench_brush.rs` | `--bench-brush`: pointer move to frame while painting |
| `bench_save.rs` | `--bench-save`: sumi's format and incremental backups |
| `demo.rs` | The generated 24 MP, 10-layer document for `--demo` and the benchmarks |

## Decisions

| Date | Decision |
|---|---|
| 2026-11-28 | sumi opens on a blank white 1920×1080 canvas, as MS Paint does, rather than an empty window: painting can start at once. |
| 2026-11-28 | Ctrl+0 fits the image and Ctrl+1 shows it at 100%, as in Photoshop and GIMP (Paint.NET uses Ctrl+B and Ctrl+0). |
| 2026-11-28 | A stroke previews through a working copy of the document and the composite cache, the same path as every other edit, rather than a special overlay in the presenter: the preview is exactly what's committed. Shapes, text and moving pixels do the same. |
| 2026-11-28 | Saving to a flat format flattens the file, not the open image, after saying so. |
| 2026-11-28 | The selection outline is dashed but doesn't march: marching ants would wake the CPU several times a second whenever something is selected, against zero idle CPU. |
| 2026-11-28 | A floating selection keeps the layer as it was before the pixels were lifted, and each drag is its own history entry; it stays floating only while the image is at the version its last move made, so undo or any other edit simply ends it, with no special undo of its own. |
| 2026-11-28 | Moves are by whole pixels; scaling and rotating a floating selection (with a nearest-neighbor preview) come with phase 4's rotate. |
| 2026-11-28 | The text tool uses the bundled monospace font, so fude-editor's own monospace layout places the caret and selection; choosing system fonts is a later goal. Escape finishes text rather than discarding it, so nothing typed is lost to a key. |
| 2026-11-28 | Tabs swap the image in view into the app's fields rather than indexing a list everywhere: the rest of the code is about "the image", as before tabs. |
| 2026-11-28 | Hot exit is on by default and backups are in sumi's own format, reusing compressed tiles: unsaved work survives quitting and crashes at a cost proportional to what changed. |
