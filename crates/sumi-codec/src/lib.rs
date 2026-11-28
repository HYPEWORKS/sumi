//! Image formats: PNG and JPEG for now (GIF, WebP, BMP, ICO, OpenRaster and sumi's own
//! format come in phases 3 and 4), with the metadata a file brings kept to be written
//! back (`ARCHITECTURE.md`, "Files and formats").
//!
//! Pixels are premultiplied in sumi and straight in files: the conversion happens here
//! and nowhere else. Decoders read untrusted files, so sizes are checked against limits
//! before anything is allocated.

mod exif;
mod jpeg;
mod png;

use sumi_image::{Metadata, Px, TILE, Tile, TileGrid};

/// A file format sumi reads and writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Png,
    Jpeg,
}

impl Format {
    pub const ALL: [Format; 2] = [Format::Png, Format::Jpeg];

    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
        }
    }

    /// File extensions, the usual one first.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Format::Png => &["png"],
            Format::Jpeg => &["jpg", "jpeg", "jpe", "jfif"],
        }
    }

    /// Whether it keeps transparency (JPEG doesn't: saving flattens onto a color).
    pub fn has_alpha(self) -> bool {
        match self {
            Format::Png => true,
            Format::Jpeg => false,
        }
    }

    /// The format a file name's extension says.
    pub fn from_path(path: &std::path::Path) -> Option<Format> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Format::ALL
            .into_iter()
            .find(|f| f.extensions().contains(&ext.as_str()))
    }

    /// The format a file's first bytes say.
    pub fn detect(bytes: &[u8]) -> Option<Format> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Format::Png)
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Format::Jpeg)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Not a format sumi reads.
    Unsupported,
    /// Larger than the limit (the app asks before opening such images).
    TooLarge { width: u64, height: u64 },
    /// The file is damaged or not what it says it is.
    Corrupt(String),
    /// Writing failed.
    Encode(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unsupported => f.write_str("not an image format sumi can open"),
            Error::TooLarge { width, height } => {
                write!(f, "the image is too large ({width} × {height})")
            }
            Error::Corrupt(why) => write!(f, "the image is damaged: {why}"),
            Error::Encode(why) => write!(f, "couldn't write the image: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// How large an image decoders accept.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_pixels: u64,
}

impl Default for Limits {
    /// 1 G pixels (a 32K × 32K image: 4 GB in memory).
    fn default() -> Limits {
        Limits {
            max_pixels: 1 << 30,
        }
    }
}

impl Limits {
    fn check(&self, width: u64, height: u64) -> Result<(), Error> {
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("the image is empty".into()));
        }
        if width > u64::from(u32::MAX / 2)
            || height > u64::from(u32::MAX / 2)
            || width * height > self.max_pixels
        {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }
}

/// An image read from a file: one layer of tiles, and what else the file had.
#[derive(Debug)]
pub struct Decoded {
    pub tiles: TileGrid,
    pub metadata: Metadata,
    pub format: Format,
}

/// Reads an image file's bytes.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Decoded, Error> {
    match Format::detect(bytes) {
        Some(Format::Png) => png::decode(bytes, limits),
        Some(Format::Jpeg) => jpeg::decode(bytes, limits),
        None => Err(Error::Unsupported),
    }
}

/// How to write an image.
#[derive(Clone, Copy, Debug)]
pub struct EncodeOptions {
    /// JPEG quality, 1 to 100.
    pub jpeg_quality: u8,
    /// What a format without transparency flattens onto.
    pub background: Px,
}

impl Default for EncodeOptions {
    fn default() -> EncodeOptions {
        EncodeOptions {
            jpeg_quality: 90,
            background: Px::WHITE,
        }
    }
}

/// Writes a flattened image (the composite) in `format`, with `metadata`.
pub fn encode(
    image: &TileGrid,
    metadata: &Metadata,
    format: Format,
    options: &EncodeOptions,
) -> Result<Vec<u8>, Error> {
    match format {
        Format::Png => png::encode(image, metadata),
        Format::Jpeg => jpeg::encode(image, metadata, options),
    }
}

/// Builds tiles from straight-alpha RGBA rows, `width` × `height`.
pub(crate) fn tiles_from_rgba(width: u32, height: u32, rgba: &[u8]) -> TileGrid {
    let stride = width as usize * 4;
    TileGrid::from_fn(width, height, |col, row| {
        let (x0, y0) = (col as usize * TILE, row as usize * TILE);
        let w = (width as usize - x0).min(TILE);
        let h = (height as usize - y0).min(TILE);
        let mut tile = Tile::Empty;
        let px = tile.pixels_mut();
        for y in 0..h {
            let src = &rgba[(y0 + y) * stride + x0 * 4..][..w * 4];
            for (d, s) in px[y * TILE..y * TILE + w]
                .iter_mut()
                .zip(src.as_chunks::<4>().0)
            {
                *d = Px::from_straight(s[0], s[1], s[2], s[3]).0;
            }
        }
        tile.demoted()
    })
}

/// The image as straight-alpha RGBA rows, or RGB flattened onto `background` when
/// `alpha` is false.
pub(crate) fn rgba_rows(image: &TileGrid, alpha: bool, background: Px) -> Vec<u8> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let bpp = if alpha { 4 } else { 3 };
    let mut out = vec![0u8; w * h * bpp];
    for (col, row, tile) in image.tiles() {
        let b = image.tile_bounds(col, row);
        for y in 0..b.h as usize {
            for x in 0..b.w as usize {
                let p = tile.pixel(x, y);
                let i = ((b.y as usize + y) * w + b.x as usize + x) * bpp;
                if alpha {
                    out[i..i + 4].copy_from_slice(&p.to_straight());
                } else {
                    let o = p.over(background);
                    out[i..i + 3].copy_from_slice(&[o.r(), o.g(), o.b()]);
                }
            }
        }
    }
    out
}

/// Whether every pixel is opaque.
pub(crate) fn is_opaque(image: &TileGrid) -> bool {
    image.tiles().all(|(col, row, t)| match t {
        Tile::Empty => false,
        Tile::Uniform(p) => p.is_opaque(),
        Tile::Pixels(p) => {
            let b = image.tile_bounds(col, row);
            (0..b.h as usize).all(|y| {
                p[y * TILE..y * TILE + b.w as usize]
                    .iter()
                    .all(|&v| v >> 24 == 255)
            })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumi_image::Rect;

    fn image() -> TileGrid {
        let mut g = TileGrid::filled(150, 90, Px::opaque(0x204080));
        g.fill_rect(
            Rect::new(10, 10, 40, 30),
            Px::from_straight(255, 128, 0, 128),
        );
        for x in 0..150 {
            g.set_pixel(x, 50, Px::from_straight(x as u8, 255 - x as u8, 7, 255));
        }
        g
    }

    #[test]
    fn png_round_trips_pixels_and_metadata() {
        let img = image();
        let meta = Metadata {
            icc: Some(vec![1, 2, 3, 4, 5].into()),
            exif: Some(b"MM\0*\0\0\0\x08\0\0".to_vec().into()),
            text: vec![
                ("Comment".into(), "made in sumi".into()),
                ("Title".into(), "日本語".into()),
            ],
        };
        let bytes = encode(&img, &meta, Format::Png, &EncodeOptions::default()).unwrap();
        assert_eq!(Format::detect(&bytes), Some(Format::Png));
        let d = decode(&bytes, Limits::default()).unwrap();
        assert_eq!(d.format, Format::Png);
        for y in 0..90 {
            for x in 0..150 {
                // Premultiplied → straight → premultiplied is exact for what came from
                // straight in the first place.
                assert_eq!(d.tiles.pixel(x, y), img.pixel(x, y), "({x}, {y})");
            }
        }
        assert_eq!(d.metadata, meta);
    }

    #[test]
    fn jpeg_round_trips_close_and_flattens() {
        let img = image();
        let meta = Metadata {
            icc: Some(vec![9; 300].into()),
            ..Metadata::default()
        };
        let options = EncodeOptions {
            jpeg_quality: 95,
            background: Px::WHITE,
        };
        let bytes = encode(&img, &meta, Format::Jpeg, &options).unwrap();
        assert_eq!(Format::detect(&bytes), Some(Format::Jpeg));
        let d = decode(&bytes, Limits::default()).unwrap();
        assert_eq!((d.tiles.width(), d.tiles.height()), (150, 90));
        let near = |a: Px, b: Px| {
            (0..3).all(|i| {
                (i32::from(a.to_straight()[i]) - i32::from(b.to_straight()[i])).abs() <= 12
            })
        };
        let flat = |x, y| img.pixel(x, y).over(Px::WHITE);
        assert!(near(d.tiles.pixel(80, 70), flat(80, 70)));
        assert!(
            near(d.tiles.pixel(25, 25), flat(25, 25)),
            "flattened onto white"
        );
        assert!(d.tiles.pixel(25, 25).is_opaque());
        assert_eq!(d.metadata.icc, meta.icc);
    }

    #[test]
    fn rejects_what_it_cannot_read() {
        assert_eq!(
            decode(b"GIF89a", Limits::default()).unwrap_err(),
            Error::Unsupported
        );
        assert!(matches!(
            decode(b"\x89PNG\r\n\x1a\nxx", Limits::default()),
            Err(Error::Corrupt(_))
        ));
        assert!(matches!(
            decode(&[0xFF, 0xD8, 0xFF, 0, 0], Limits::default()),
            Err(Error::Corrupt(_))
        ));
        let bytes = encode(
            &image(),
            &Metadata::default(),
            Format::Png,
            &EncodeOptions::default(),
        )
        .unwrap();
        assert_eq!(
            decode(&bytes, Limits { max_pixels: 1000 }).unwrap_err(),
            Error::TooLarge {
                width: 150,
                height: 90
            }
        );
        assert_eq!(Format::from_path("a/B.JPG".as_ref()), Some(Format::Jpeg));
        assert_eq!(Format::from_path("a/b.gif".as_ref()), None);
    }
}
