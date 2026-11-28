//! Decoding arbitrary bytes never panics or allocates past the limit; whatever decodes
//! encodes again and decodes to the same pixels (PNG) or the same size (JPEG).

#![no_main]

use libfuzzer_sys::fuzz_target;
use sumi_codec::{EncodeOptions, Format, Limits};

fuzz_target!(|data: &[u8]| {
    // Small limits, so huge headers fail fast instead of allocating.
    let limits = Limits { max_pixels: 1 << 20 };
    // Try both decoders on the same bytes, behind their magic numbers.
    for magic in [&b"\x89PNG\r\n\x1a\n"[..], &[0xFF, 0xD8, 0xFF][..], &[][..]] {
        let mut bytes = magic.to_vec();
        bytes.extend_from_slice(data);
        let Ok(d) = sumi_codec::decode(&bytes, limits) else {
            continue;
        };
        let (w, h) = (d.tiles.width(), d.tiles.height());
        assert!(u64::from(w) * u64::from(h) <= limits.max_pixels);
        let again = sumi_codec::encode(&d.tiles, &d.metadata, d.format, &EncodeOptions::default()).expect("re-encodes");
        let back = sumi_codec::decode(&again, limits).expect("decodes what it encoded");
        assert_eq!((back.tiles.width(), back.tiles.height()), (w, h));
        if d.format == Format::Png {
            for y in (0..h as i64).step_by(7) {
                for x in (0..w as i64).step_by(7) {
                    assert_eq!(back.tiles.pixel(x, y), d.tiles.pixel(x, y));
                }
            }
        }
    }
});
