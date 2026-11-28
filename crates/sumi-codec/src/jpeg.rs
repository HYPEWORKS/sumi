//! JPEG: decoded with `zune-jpeg`, encoded with `jpeg-encoder`. The ICC profile and EXIF
//! are kept; EXIF's orientation is applied on opening, and set back to upright in what's
//! kept, since the pixels now are.

use std::io::Cursor;

use sumi_image::{Metadata, TileGrid};
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

use crate::{Decoded, EncodeOptions, Error, Format, Limits, exif, rgba_rows, tiles_from_rgba};

fn corrupt(e: impl std::fmt::Debug) -> Error {
    Error::Corrupt(format!("{e:?}"))
}

pub fn decode(bytes: &[u8], limits: Limits) -> Result<Decoded, Error> {
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(65535)
        .set_max_height(65535);
    let mut decoder = JpegDecoder::new_with_options(Cursor::new(bytes), options);
    decoder.decode_headers().map_err(corrupt)?;
    let info = decoder
        .info()
        .ok_or_else(|| Error::Corrupt("no image header".into()))?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    limits.check(u64::from(w), u64::from(h))?;
    let mut exif_data = decoder.exif().cloned();
    let icc = decoder.icc_profile();
    let rgba = decoder.decode().map_err(corrupt)?;
    if rgba.len() < (w * h * 4) as usize {
        return Err(Error::Corrupt("short image data".into()));
    }
    let orientation = exif_data
        .as_deref()
        .and_then(exif::orientation)
        .unwrap_or(1);
    let (rgba, w, h) = exif::orient(rgba, w, h, orientation);
    if orientation != 1
        && let Some(e) = &mut exif_data
    {
        exif::set_orientation(e, 1);
    }
    Ok(Decoded {
        tiles: tiles_from_rgba(w, h, &rgba),
        metadata: Metadata {
            icc: icc.map(Into::into),
            exif: exif_data.map(Into::into),
            text: Vec::new(),
        },
        format: Format::Jpeg,
    })
}

pub fn encode(
    image: &TileGrid,
    metadata: &Metadata,
    options: &EncodeOptions,
) -> Result<Vec<u8>, Error> {
    let (w, h) = (image.width(), image.height());
    if w > 65535 || h > 65535 {
        return Err(Error::Encode(format!(
            "JPEG holds at most 65535 × 65535 pixels, not {w} × {h}"
        )));
    }
    let rgb = rgba_rows(image, false, options.background);
    let mut out = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut out, options.jpeg_quality.clamp(1, 100));
    let e = |e: jpeg_encoder::EncodingError| Error::Encode(e.to_string());
    if let Some(icc) = &metadata.icc {
        encoder.add_icc_profile(icc).map_err(e)?;
    }
    if let Some(exif) = &metadata.exif {
        encoder.add_exif_metadata(exif).map_err(e)?;
    }
    encoder
        .encode(&rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb)
        .map_err(e)?;
    Ok(out)
}
