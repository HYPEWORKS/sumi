//! PNG through the `png` crate: every color type and bit depth in, RGBA (or RGB when
//! opaque) out; the ICC profile, EXIF and text chunks kept.

use std::borrow::Cow;
use std::io::Cursor;

use sumi_image::{Metadata, Px, TileGrid};

use crate::{Decoded, Error, Format, Limits, is_opaque, rgba_rows, tiles_from_rgba};

fn corrupt(e: impl std::fmt::Display) -> Error {
    Error::Corrupt(e.to_string())
}

pub fn decode(bytes: &[u8], limits: Limits) -> Result<Decoded, Error> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_limits(png::Limits {
        bytes: usize::try_from(limits.max_pixels.saturating_mul(4).saturating_add(1 << 24))
            .unwrap_or(usize::MAX),
    });
    let mut reader = decoder.read_info().map_err(corrupt)?;
    let info = reader.info();
    limits.check(u64::from(info.width), u64::from(info.height))?;
    let mut metadata = Metadata {
        icc: info.icc_profile.as_ref().map(|p| p.to_vec().into()),
        exif: info.exif_metadata.as_ref().map(|p| p.to_vec().into()),
        text: Vec::new(),
    };
    for t in &info.uncompressed_latin1_text {
        metadata.text.push((t.keyword.clone(), t.text.clone()));
    }
    for t in &info.compressed_latin1_text {
        let mut t = t.clone();
        if t.decompress_text().is_ok()
            && let Ok(text) = t.get_text()
        {
            metadata.text.push((t.keyword.clone(), text));
        }
    }
    for t in &info.utf8_text {
        let mut t = t.clone();
        if t.decompress_text().is_ok()
            && let Ok(text) = t.get_text()
        {
            metadata.text.push((t.keyword.clone(), text));
        }
    }
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| Error::Corrupt("too large".into()))?;
    let mut buf = vec![0u8; size];
    let out = reader.next_frame(&mut buf).map_err(corrupt)?;
    let (w, h) = (out.width as usize, out.height as usize);
    let rgba: Cow<'_, [u8]> = match out.color_type {
        png::ColorType::Rgba => Cow::Borrowed(&buf[..w * h * 4]),
        png::ColorType::Rgb => Cow::Owned(
            buf[..w * h * 3]
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
        ),
        png::ColorType::GrayscaleAlpha => Cow::Owned(
            buf[..w * h * 2]
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
        ),
        png::ColorType::Grayscale => {
            Cow::Owned(buf[..w * h].iter().flat_map(|&g| [g, g, g, 255]).collect())
        }
        png::ColorType::Indexed => return Err(Error::Corrupt("palette not expanded".into())),
    };
    Ok(Decoded {
        tiles: tiles_from_rgba(out.width, out.height, &rgba),
        metadata,
        format: Format::Png,
    })
}

pub fn encode(image: &TileGrid, metadata: &Metadata) -> Result<Vec<u8>, Error> {
    let alpha = !is_opaque(image);
    let rows = rgba_rows(image, alpha, Px::WHITE);
    let mut info = png::Info::with_size(image.width(), image.height());
    info.color_type = if alpha {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    };
    info.bit_depth = png::BitDepth::Eight;
    info.icc_profile = metadata.icc.as_deref().map(|p| Cow::Owned(p.to_vec()));
    info.exif_metadata = metadata.exif.as_deref().map(|p| Cow::Owned(p.to_vec()));
    let mut out = Vec::new();
    {
        let mut encoder =
            png::Encoder::with_info(&mut out, info).map_err(|e| Error::Encode(e.to_string()))?;
        encoder.set_compression(png::Compression::Balanced);
        for (keyword, text) in &metadata.text {
            let latin1 =
                text.chars().all(|c| (c as u32) < 256) && keyword.chars().all(|c| (c as u32) < 256);
            let r = if latin1 {
                encoder.add_text_chunk(keyword.clone(), text.clone())
            } else {
                encoder.add_itxt_chunk(keyword.clone(), text.clone())
            };
            r.map_err(|e| Error::Encode(e.to_string()))?;
        }
        let mut writer = encoder
            .write_header()
            .map_err(|e| Error::Encode(e.to_string()))?;
        writer
            .write_image_data(&rows)
            .map_err(|e| Error::Encode(e.to_string()))?;
        writer.finish().map_err(|e| Error::Encode(e.to_string()))?;
    }
    Ok(out)
}
