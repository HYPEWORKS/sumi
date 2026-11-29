# sumi-codec

Image formats: sumi's own (`.sumi`), PNG and JPEG; GIF, WebP, BMP, ICO and OpenRaster come in phase 4 (`ARCHITECTURE.md`, "Files and formats"). Pixels are premultiplied in sumi and straight in files: the conversion happens here and nowhere else.

Dependencies: `sumi-image`; `png`, `zune-jpeg` (with `zune-core`), `jpeg-encoder` and `ruzstd`, all pure Rust. Used by `sumi` and `xtask`.

## Reading

[`decode`] gives a document in every format (the flat ones as one layer, "Background", with their metadata). It tells the format by its first bytes, checks the size against [`Limits`] (1 G pixels by default) before allocating anything, and builds tiles straight from the decoded rows (tiles of one color come out uniform: no pixel memory).

- **PNG:** every color type and bit depth, through `png`'s expansion to 8 bits (palettes, grayscale and 16-bit become RGB or RGBA). Its allocation limit is set from ours.
- **JPEG:** decoded to RGBA. Its EXIF orientation is applied, so a photo opens upright, and set back to 1 in the EXIF that's kept, since the pixels now are upright (`exif.rs`, which reads just enough TIFF to find the tag, in either byte order).

## Writing

[`encode_document`] writes every layer in sumi's format and the flattened composite in the others; [`encode`] writes a flattened image:

- **PNG:** RGBA, or RGB when every pixel is opaque (smaller, and lossless either way); `png`'s balanced compression.
- **JPEG:** flattened onto a color (the app passes the secondary color, white by default), quality 90.

## sumi's format

`.sumi` (`native.rs`) keeps a document as it is in memory: the canvas size, every layer (name, visibility, opacity, blend mode, lock) as its tiles, the current layer, the selection (a rectangle, or the mask's tiles) and the metadata. It's what saving keeps layers in, and what hot-exit backups are.

- **Tiles as they are:** an empty tile is one byte, a tile of one color five; a pixel tile is its 16 KB, each byte less the same channel's byte of the pixel before (smooth images then compress far better; it's exact), compressed with zstd (`ruzstd`, pure Rust, its fastest level, about zstd's level 1). Coverage tiles of a selection mask the same way, a byte per pixel.
- **A preview first:** a flattened PNG at most 256 pixels a side, right after the header, for thumbnails and a quick first look at a large file (`native::preview` reads it without the rest).
- **In parallel:** tiles are compressed and decompressed on every core.
- **Only what changed:** a [`TileCache`] keeps each tile's compressed bytes by its storage (the `Arc` its pixels live in, held by the cache so its address can't be reused), so writing a document again after a stroke compresses only the tiles the stroke touched. Each open image keeps one, for saves and backups alike.
- **Untrusted input:** sizes are checked against the limits before allocating, lengths against what's left, and a tile that decompresses to the wrong size is an error. Every way of cutting a file short is an error, not a panic (a test), and the decoder is fuzzed with the others.

On the generated 24 MP, 10-layer document (163 MB of layer pixels; `sumi --bench-save`, 32 threads): writing it takes 94 ms and makes a 50 MB file; writing it again after a stroke 24 ms; reading it 48 ms.

## Metadata

What a file had that sumi doesn't use is kept in the document ([`Metadata`]) and written back when saving: the ICC profile (PNG `iCCP`, JPEG `APP2`), EXIF (PNG `eXIf`, JPEG `APP1`) and PNG text chunks (`tEXt`, `zTXt` and `iTXt` in; `tEXt`, or `iTXt` for text Latin-1 can't hold, out). v1 treats pixels as sRGB and keeps the profile intact; converting on load is a later goal.

## Performance

*(phase 5)* The budgets for opening a 24 MP JPEG (a preview in 100 ms through the DCT's 1/8 scaling, editable in 500 ms) are measured on the image corpus; for now a file decodes whole on a worker.

## Testing

Round trips: sumi's format exactly (layers, properties, the selection, metadata), and its tile cache;  PNG pixels exactly (premultiplied → straight → premultiplied is exact for what came from straight) and its metadata; JPEG within its quantization, flattened onto white, with its ICC profile; EXIF orientation in both byte orders; rejecting what isn't an image, damaged files, and images over the limit. The decoders are fuzzed ([fuzz](../../fuzz/README.md)): arbitrary bytes never panic or get past the limit, and what decodes round-trips.

[`decode`]: src/lib.rs
[`encode`]: src/lib.rs
[`encode_document`]: src/lib.rs
[`TileCache`]: src/native.rs
[`Limits`]: src/lib.rs
[`Metadata`]: ../sumi-image/src/document.rs
