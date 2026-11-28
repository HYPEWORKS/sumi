# sumi-codec

Image formats: PNG and JPEG for now; GIF, WebP, BMP, ICO, OpenRaster and sumi's own format come in phases 3 and 4 (`ARCHITECTURE.md`, "Files and formats"). Pixels are premultiplied in sumi and straight in files: the conversion happens here and nowhere else.

Dependencies: `sumi-image`; `png`, `zune-jpeg` (with `zune-core`) and `jpeg-encoder`, all pure Rust. Used by `sumi` and `xtask`.

## Reading

[`decode`] tells the format by its first bytes, checks the size against [`Limits`] (1 G pixels by default) before allocating anything, and builds tiles straight from the decoded rows (tiles of one color come out uniform: no pixel memory).

- **PNG:** every color type and bit depth, through `png`'s expansion to 8 bits (palettes, grayscale and 16-bit become RGB or RGBA). Its allocation limit is set from ours.
- **JPEG:** decoded to RGBA. Its EXIF orientation is applied, so a photo opens upright, and set back to 1 in the EXIF that's kept, since the pixels now are upright (`exif.rs`, which reads just enough TIFF to find the tag, in either byte order).

## Writing

[`encode`] writes a flattened image (the composite):

- **PNG:** RGBA, or RGB when every pixel is opaque (smaller, and lossless either way); `png`'s balanced compression.
- **JPEG:** flattened onto a color (the app passes the secondary color, white by default), quality 90.

## Metadata

What a file had that sumi doesn't use is kept in the document ([`Metadata`]) and written back when saving: the ICC profile (PNG `iCCP`, JPEG `APP2`), EXIF (PNG `eXIf`, JPEG `APP1`) and PNG text chunks (`tEXt`, `zTXt` and `iTXt` in; `tEXt`, or `iTXt` for text Latin-1 can't hold, out). v1 treats pixels as sRGB and keeps the profile intact; converting on load is a later goal.

## Performance

*(phase 5)* The budgets for opening a 24 MP JPEG (a preview in 100 ms through the DCT's 1/8 scaling, editable in 500 ms) are measured on the image corpus; for now a file decodes whole on a worker.

## Testing

Round trips: PNG pixels exactly (premultiplied → straight → premultiplied is exact for what came from straight) and its metadata; JPEG within its quantization, flattened onto white, with its ICC profile; EXIF orientation in both byte orders; rejecting what isn't an image, damaged files, and images over the limit. The decoders are fuzzed ([fuzz](../../fuzz/README.md)): arbitrary bytes never panic or get past the limit, and what decodes round-trips.

[`decode`]: src/lib.rs
[`encode`]: src/lib.rs
[`Limits`]: src/lib.rs
[`Metadata`]: ../sumi-image/src/document.rs
