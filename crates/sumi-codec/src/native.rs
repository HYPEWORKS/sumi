//! sumi's own format, `.sumi`: every layer as tiles, as they are in memory.
//!
//! All integers little-endian:
//!
//! ```text
//! magic "SUMI\r\n\x1a\n", version u32
//! preview: u32 length, a small flattened PNG (for thumbnails and a quick first look)
//! width u32, height u32, layer count u32, current layer u32
//! per layer: name (u32 length, UTF-8), visible u8, opacity u8, blend mode (u8 length,
//!   ASCII id), locked u8, then its tiles row by row:
//!     0 empty | 1 one color (u32 premultiplied 0xAARRGGBB) | 2 pixels (u32 length, zstd)
//! selection: 0 none | 1 rectangle (i32 x, y, w, h) | 2 mask, tile by tile:
//!     0 empty | 1 full | 2 coverage (u32 length, zstd)
//! metadata: ICC and EXIF (u32 length, 0 for none), text (u32 count, then length-prefixed
//!   keyword and text pairs)
//! ```
//!
//! Pixel tiles are 4096 premultiplied pixels (`0xAARRGGBB`, little-endian), each byte less
//! the same channel's byte of the pixel before it, then zstd; coverage tiles the same with
//! one byte per pixel. The delta makes smooth images compress far better, and both steps
//! are exact.

use std::collections::HashMap;
use std::sync::Arc;

use sumi_image::{
    BlendMode, Document, Layer, MaskGrid, MaskTile, Metadata, Px, Rect, Selection, TILE_AREA, Tile,
    TileGrid,
};

use crate::{Error, Limits};

pub const MAGIC: &[u8; 8] = b"SUMI\r\n\x1a\n";
const VERSION: u32 = 1;

/// Compressed tiles kept from one save to the next, by storage: a backup taken after a
/// stroke compresses only the tiles the stroke touched.
#[derive(Default)]
pub struct TileCache {
    pixels: HashMap<usize, (Tile, Arc<Vec<u8>>)>,
}

impl TileCache {
    pub fn len(&self) -> usize {
        self.pixels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pixels.is_empty()
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// `f` over `items` on every core, results in order.
fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if items.len() < 16 {
        return items.iter().map(&f).collect();
    }
    let per = items.len().div_ceil(threads());
    std::thread::scope(|s| {
        let handles: Vec<_> = items
            .chunks(per)
            .map(|c| s.spawn(|| c.iter().map(&f).collect::<Vec<R>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("a worker panicked"))
            .collect()
    })
}

fn compress(bytes: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest)
}

fn decompress(bytes: &[u8], len: usize) -> Result<Vec<u8>, Error> {
    let mut decoder = ruzstd::decoding::StreamingDecoder::new(bytes)
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    let mut out = Vec::with_capacity(len);
    std::io::Read::read_to_end(
        &mut std::io::Read::take(&mut decoder, len as u64 + 1),
        &mut out,
    )
    .map_err(|e| Error::Corrupt(e.to_string()))?;
    if out.len() != len {
        return Err(Error::Corrupt("a tile is the wrong size".into()));
    }
    Ok(out)
}

fn pixels_bytes(p: &[u32]) -> Vec<u8> {
    let mut b: Vec<u8> = p.iter().flat_map(|v| v.to_le_bytes()).collect();
    for i in (4..b.len()).rev() {
        b[i] = b[i].wrapping_sub(b[i - 4]);
    }
    b
}

fn bytes_pixels(mut b: Vec<u8>) -> Vec<u32> {
    for i in 4..b.len() {
        b[i] = b[i].wrapping_add(b[i - 4]);
    }
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect()
}

fn coverage_bytes(c: &[u8]) -> Vec<u8> {
    let mut b = c.to_vec();
    for i in (1..b.len()).rev() {
        b[i] = b[i].wrapping_sub(b[i - 1]);
    }
    b
}

fn bytes_coverage(mut b: Vec<u8>) -> Vec<u8> {
    for i in 1..b.len() {
        b[i] = b[i].wrapping_add(b[i - 1]);
    }
    b
}

struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend(v.to_le_bytes());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
    }
}

/// Writes `doc`, with `preview` (a small PNG) for a quick look. `cache` keeps compressed
/// tiles for the next write.
pub fn encode(doc: &Document, preview: &[u8], cache: &mut TileCache) -> Vec<u8> {
    // Compress the pixel tiles the cache doesn't have, on every core.
    let mut wanted: HashMap<usize, Tile> = HashMap::new();
    for l in doc.layers() {
        for (_, _, t) in l.tiles.tiles() {
            if let Some(id) = t.storage_id() {
                wanted.entry(id).or_insert_with(|| t.clone());
            }
        }
    }
    let new: Vec<(usize, Tile)> = wanted
        .iter()
        .filter(|(id, _)| !cache.pixels.contains_key(id))
        .map(|(id, t)| (*id, t.clone()))
        .collect();
    let compressed = parallel(&new, |(_, t)| match t {
        Tile::Pixels(p) => compress(&pixels_bytes(&p[..])),
        _ => Vec::new(),
    });
    for ((id, t), c) in new.into_iter().zip(compressed) {
        cache.pixels.insert(id, (t, Arc::new(c)));
    }
    // Forget what this document no longer holds.
    cache.pixels.retain(|id, _| wanted.contains_key(id));

    let mut o = Out(Vec::with_capacity(64 + preview.len()));
    o.0.extend_from_slice(MAGIC);
    o.u32(VERSION);
    o.bytes(preview);
    o.u32(doc.width());
    o.u32(doc.height());
    o.u32(doc.layers().len() as u32);
    o.u32(doc.current() as u32);
    for l in doc.layers() {
        o.bytes(l.name.as_bytes());
        o.u8(u8::from(l.visible));
        o.u8(l.opacity);
        let id = l.blend.id().as_bytes();
        o.u8(id.len() as u8);
        o.0.extend_from_slice(id);
        o.u8(u8::from(l.locked));
        for (_, _, t) in l.tiles.tiles() {
            match t {
                Tile::Empty => o.u8(0),
                Tile::Uniform(px) => {
                    o.u8(1);
                    o.u32(px.0);
                }
                Tile::Pixels(_) => {
                    o.u8(2);
                    let id = t.storage_id().expect("pixels have storage");
                    o.bytes(&cache.pixels[&id].1);
                }
            }
        }
    }
    match doc.selection() {
        Selection::None => o.u8(0),
        Selection::Rect(r) => {
            o.u8(1);
            for v in [r.x, r.y, r.w, r.h] {
                o.i32(v);
            }
        }
        Selection::Mask(m) => {
            o.u8(2);
            let tiles: Vec<MaskTile> = m.tiles().map(|(_, _, t)| t.clone()).collect();
            let packed = parallel(&tiles, |t| match t {
                MaskTile::Coverage(c) => compress(&coverage_bytes(&c[..])),
                _ => Vec::new(),
            });
            for (t, p) in tiles.iter().zip(packed) {
                match t {
                    MaskTile::Empty => o.u8(0),
                    MaskTile::Full => o.u8(1),
                    MaskTile::Coverage(_) => {
                        o.u8(2);
                        o.bytes(&p);
                    }
                }
            }
        }
    }
    let m = doc.metadata();
    o.bytes(m.icc.as_deref().unwrap_or(&[]));
    o.bytes(m.exif.as_deref().unwrap_or(&[]));
    o.u32(m.text.len() as u32);
    for (k, t) in &m.text {
        o.bytes(k.as_bytes());
        o.bytes(t.as_bytes());
    }
    o.0
}

struct In<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.b.len())
            .ok_or_else(|| Error::Corrupt("cut short".into()))?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i32(&mut self) -> Result<i32, Error> {
        Ok(self.u32()? as i32)
    }
    fn bytes(&mut self) -> Result<&'a [u8], Error> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn string(&mut self) -> Result<String, Error> {
        String::from_utf8(self.bytes()?.to_vec())
            .map_err(|_| Error::Corrupt("a name isn't UTF-8".into()))
    }
}

/// A tile as stored, before decompressing.
enum Stored<'a> {
    Empty,
    Uniform(u32),
    Packed(&'a [u8]),
}

/// The preview PNG alone, without reading the rest.
pub fn preview(bytes: &[u8]) -> Option<&[u8]> {
    let mut r = In { b: bytes, at: 0 };
    (r.take(8).ok()? == MAGIC && r.u32().ok()? == VERSION).then_some(())?;
    r.bytes().ok()
}

/// Reads a `.sumi` file.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Document, Error> {
    let mut r = In { b: bytes, at: 0 };
    if r.take(8)? != MAGIC {
        return Err(Error::Unsupported);
    }
    let version = r.u32()?;
    if version != VERSION {
        return Err(Error::Corrupt(format!(
            "made by a newer sumi (format {version})"
        )));
    }
    r.bytes()?;
    let (w, h) = (r.u32()?, r.u32()?);
    limits.check(u64::from(w), u64::from(h))?;
    let count = r.u32()? as usize;
    let current = r.u32()? as usize;
    if count == 0 || count > 10_000 {
        return Err(Error::Corrupt("no layers".into()));
    }
    let cols = w.div_ceil(64) as usize;
    let rows = h.div_ceil(64) as usize;
    let mut layers = Vec::with_capacity(count);
    for _ in 0..count {
        let name = r.string()?;
        let visible = r.u8()? != 0;
        let opacity = r.u8()?;
        let id_len = r.u8()? as usize;
        let id = std::str::from_utf8(r.take(id_len)?).unwrap_or("");
        let blend = BlendMode::from_id(id).unwrap_or_default();
        let locked = r.u8()? != 0;
        let mut stored = Vec::with_capacity(cols * rows);
        for _ in 0..cols * rows {
            stored.push(match r.u8()? {
                0 => Stored::Empty,
                1 => Stored::Uniform(r.u32()?),
                2 => Stored::Packed(r.bytes()?),
                k => return Err(Error::Corrupt(format!("a tile of kind {k}"))),
            });
        }
        let tiles = parallel(&stored, |s| -> Result<Tile, Error> {
            Ok(match s {
                Stored::Empty => Tile::Empty,
                Stored::Uniform(v) => Tile::uniform(Px(*v)),
                Stored::Packed(b) => {
                    let px = bytes_pixels(decompress(b, TILE_AREA * 4)?);
                    let mut t = Tile::Empty;
                    t.pixels_mut().copy_from_slice(&px);
                    t
                }
            })
        });
        let tiles: Vec<Tile> = tiles.into_iter().collect::<Result<_, _>>()?;
        let mut it = tiles.into_iter();
        let grid = TileGrid::from_fn(w, h, |_, _| it.next().unwrap_or_default());
        let mut layer = Layer::with_tiles(name, grid);
        layer.visible = visible;
        layer.opacity = opacity;
        layer.blend = blend;
        layer.locked = locked;
        layers.push(layer);
    }
    let selection = match r.u8()? {
        0 => Selection::None,
        1 => {
            let (x, y, rw, rh) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
            Selection::rect(Rect::new(x, y, rw, rh), w, h)
        }
        2 => {
            let mut stored = Vec::with_capacity(cols * rows);
            for _ in 0..cols * rows {
                stored.push(match r.u8()? {
                    0 => Stored::Empty,
                    1 => Stored::Uniform(255),
                    2 => Stored::Packed(r.bytes()?),
                    k => return Err(Error::Corrupt(format!("a mask tile of kind {k}"))),
                });
            }
            let tiles = parallel(&stored, |s| -> Result<MaskTile, Error> {
                Ok(match s {
                    Stored::Empty => MaskTile::Empty,
                    Stored::Uniform(_) => MaskTile::Full,
                    Stored::Packed(b) => {
                        let c = bytes_coverage(decompress(b, TILE_AREA)?);
                        let mut t = MaskTile::Empty;
                        t.values_mut().copy_from_slice(&c);
                        t
                    }
                })
            });
            let tiles: Vec<MaskTile> = tiles.into_iter().collect::<Result<_, _>>()?;
            let mut it = tiles.into_iter();
            Selection::Mask(MaskGrid::from_fn(w, h, |_, _| {
                it.next().unwrap_or_default()
            }))
        }
        k => return Err(Error::Corrupt(format!("a selection of kind {k}"))),
    };
    let nonempty = |b: &[u8]| (!b.is_empty()).then(|| Arc::<[u8]>::from(b));
    let icc = nonempty(r.bytes()?);
    let exif = nonempty(r.bytes()?);
    let n = r.u32()? as usize;
    let mut text = Vec::with_capacity(n.min(1024));
    for _ in 0..n {
        text.push((r.string()?, r.string()?));
    }
    let mut doc = Document::from_layers(w, h, layers);
    doc.set_current(current.min(count - 1));
    doc.set_selection(selection);
    *doc.metadata_mut() = Metadata { icc, exif, text };
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumi_image::Combine;

    fn doc() -> Document {
        let mut d = Document::new(300, 200, Px::WHITE);
        d.add_layer(1, Layer::new("Paint", 300, 200));
        for x in 0..300 {
            d.layer_mut(1)
                .tiles
                .set_pixel(x, 50, Px::from_straight((x % 256) as u8, 30, 200, 180));
        }
        d.layer_mut(1).blend = BlendMode::Multiply;
        d.layer_mut(1).opacity = 100;
        d.layer_mut(0).locked = true;
        let sel = Selection::ellipse(Rect::new(10, 10, 100, 80), 300, 200).combine(
            &Selection::rect(Rect::new(200, 0, 50, 50), 300, 200),
            Combine::Add,
            300,
            200,
        );
        d.set_selection(sel);
        d.metadata_mut().text = vec![("Comment".into(), "hello".into())];
        d.metadata_mut().icc = Some(vec![1, 2, 3].into());
        d
    }

    #[test]
    fn round_trips_layers_selection_and_metadata() {
        let d = doc();
        let mut cache = TileCache::default();
        let bytes = encode(&d, b"preview", &mut cache);
        assert_eq!(preview(&bytes), Some(&b"preview"[..]));
        let back = decode(&bytes, Limits::default()).unwrap();
        assert_eq!(back.layers().len(), 2);
        assert_eq!(back.current(), d.current());
        let (a, b) = (back.layer(1), d.layer(1));
        assert_eq!(
            (a.name.as_str(), a.opacity, a.blend, a.visible, a.locked),
            (b.name.as_str(), b.opacity, b.blend, b.visible, b.locked)
        );
        assert!(back.layer(0).locked);
        for y in 0..200 {
            for x in 0..300 {
                assert_eq!(back.pixel(x, y), d.pixel(x, y));
                assert_eq!(
                    back.selection().coverage(x, y),
                    d.selection().coverage(x, y)
                );
            }
        }
        assert_eq!(back.metadata(), d.metadata());
        // A uniform layer stays without pixel memory.
        assert_eq!(back.layer(0).tiles.pixel_bytes(), 0);
    }

    #[test]
    fn the_cache_compresses_only_new_tiles_and_damage_is_caught() {
        let mut d = doc();
        let mut cache = TileCache::default();
        let first = encode(&d, &[], &mut cache);
        let cached = cache.len();
        d.layer_mut(1).tiles.set_pixel(5, 150, Px::BLACK);
        let second = encode(&d, &[], &mut cache);
        assert_eq!(cache.len(), cached + 1);
        assert_ne!(first, second);
        assert_eq!(
            decode(&second, Limits::default())
                .unwrap()
                .layer(1)
                .tiles
                .pixel(5, 150),
            Px::BLACK
        );
        for cut in [10, 40, second.len() / 2, second.len() - 1] {
            assert!(decode(&second[..cut], Limits::default()).is_err());
        }
    }
}
