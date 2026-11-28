//! Just enough of EXIF (TIFF) to read and reset the orientation tag, and to turn an image
//! upright by it.

/// The orientation tag in IFD0, 1 to 8.
const ORIENTATION: u16 = 0x0112;

/// Where IFD0's orientation value is, and the byte order: `(offset, big_endian)`.
fn find(exif: &[u8]) -> Option<(usize, bool)> {
    // Data may start with the "Exif\0\0" header of the APP1 segment.
    let tiff = if exif.starts_with(b"Exif\0\0") { 6 } else { 0 };
    let t = exif.get(tiff..)?;
    let be = match t.get(..4)? {
        b"MM\0*" => true,
        b"II*\0" => false,
        _ => return None,
    };
    let u16_at = |i: usize| -> Option<u16> {
        let b = t.get(i..i + 2)?;
        Some(if be {
            u16::from_be_bytes([b[0], b[1]])
        } else {
            u16::from_le_bytes([b[0], b[1]])
        })
    };
    let u32_at = |i: usize| -> Option<u32> {
        let b = t.get(i..i + 4)?;
        let b = [b[0], b[1], b[2], b[3]];
        Some(if be {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    for k in 0..count.min(512) {
        let entry = ifd + 2 + k * 12;
        if u16_at(entry)? == ORIENTATION {
            // Type SHORT, one value, stored in the first two bytes of the value field.
            return Some((tiff + entry + 8, be));
        }
    }
    None
}

/// The orientation, if the EXIF data has one.
pub fn orientation(exif: &[u8]) -> Option<u16> {
    let (at, be) = find(exif)?;
    let b = exif.get(at..at + 2)?;
    let v = if be {
        u16::from_be_bytes([b[0], b[1]])
    } else {
        u16::from_le_bytes([b[0], b[1]])
    };
    (1..=8).contains(&v).then_some(v)
}

/// Sets the orientation in place, if there is one.
pub fn set_orientation(exif: &mut [u8], value: u16) {
    if let Some((at, be)) = find(exif) {
        let b = if be {
            value.to_be_bytes()
        } else {
            value.to_le_bytes()
        };
        exif[at..at + 2].copy_from_slice(&b);
    }
}

/// RGBA pixels `w` × `h` turned upright for EXIF orientation `o`: the pixels and their new
/// size.
pub fn orient(rgba: Vec<u8>, w: u32, h: u32, o: u16) -> (Vec<u8>, u32, u32) {
    if !(2..=8).contains(&o) {
        return (rgba, w, h);
    }
    let (w, h) = (w as usize, h as usize);
    // Orientations 5 to 8 swap width and height.
    let (nw, nh) = if o >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; rgba.len()];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                _ => (y, w - 1 - x),
            };
            let (s, d) = ((y * w + x) * 4, (ny * nw + nx) * 4);
            out[d..d + 4].copy_from_slice(&rgba[s..s + 4]);
        }
    }
    (out, nw as u32, nh as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exif(be: bool, o: u16) -> Vec<u8> {
        let mut v: Vec<u8> = if be {
            b"MM\0*\0\0\0\x08".to_vec()
        } else {
            b"II*\0\x08\0\0\0".to_vec()
        };
        let w16 =
            |v: &mut Vec<u8>, x: u16| v.extend(if be { x.to_be_bytes() } else { x.to_le_bytes() });
        w16(&mut v, 1);
        w16(&mut v, ORIENTATION);
        w16(&mut v, 3);
        v.extend(if be {
            1u32.to_be_bytes()
        } else {
            1u32.to_le_bytes()
        });
        w16(&mut v, o);
        v.extend([0, 0, 0, 0, 0, 0]);
        v
    }

    #[test]
    fn reads_and_resets_orientation_in_both_byte_orders() {
        for be in [true, false] {
            let mut e = exif(be, 6);
            assert_eq!(orientation(&e), Some(6));
            set_orientation(&mut e, 1);
            assert_eq!(orientation(&e), Some(1));
            let mut with_header = b"Exif\0\0".to_vec();
            with_header.extend(exif(be, 3));
            assert_eq!(orientation(&with_header), Some(3));
        }
        assert_eq!(orientation(b"nonsense"), None);
    }

    #[test]
    fn orientation_6_turns_clockwise() {
        // 2 × 1: red, green. Orientation 6 means the camera was turned: shown 1 × 2, red on
        // top.
        let px = vec![255, 0, 0, 255, 0, 255, 0, 255];
        let (out, w, h) = orient(px, 2, 1, 6);
        assert_eq!((w, h), (1, 2));
        assert_eq!(&out[..4], &[255, 0, 0, 255]);
        assert_eq!(&out[4..], &[0, 255, 0, 255]);
    }
}
