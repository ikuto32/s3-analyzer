//! WebCodecs codec strings from the configuration records the containers carry (the same records
//! in MP4 sample entries and in Matroska's CodecPrivate).

/// H.264 from an AVCDecoderConfigurationRecord (`avcC`): "avc1.PPCCLL".
pub fn avc(record: &[u8]) -> Option<String> {
    if record.len() < 4 || record[0] != 1 {
        return None;
    }
    Some(format!("avc1.{:02x}{:02x}{:02x}", record[1], record[2], record[3]))
}

/// HEVC from an HEVCDecoderConfigurationRecord (`hvcC`): "hvc1.1.6.L120.90" and the like
/// (`fourcc`: "hvc1" or "hev1").
pub fn hevc(record: &[u8], fourcc: &str) -> Option<String> {
    if record.len() < 13 {
        return None;
    }
    let space = match record[1] >> 6 {
        1 => "A",
        2 => "B",
        3 => "C",
        _ => "",
    };
    let tier = if record[1] & 0x20 != 0 { "H" } else { "L" };
    let profile = record[1] & 0x1f;
    let compat = u32::from_be_bytes([record[2], record[3], record[4], record[5]]).reverse_bits();
    let level = record[12];
    let mut s = format!("{fourcc}.{space}{profile}.{compat:x}.{tier}{level}");
    // the constraint bytes, without the trailing zero ones
    let cons = &record[6..12];
    let n = cons.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
    for b in &cons[..n] {
        s.push_str(&format!(".{b:x}"));
    }
    Some(s)
}

/// AV1 from an AV1CodecConfigurationRecord (`av1C`): "av01.P.LLT.DD".
pub fn av1(record: &[u8]) -> Option<String> {
    if record.len() < 4 || record[0] & 0x80 == 0 {
        return None;
    }
    let profile = record[1] >> 5;
    let level = record[1] & 0x1f;
    let tier = if record[2] & 0x80 != 0 { "H" } else { "M" };
    let depth = if record[2] & 0x20 != 0 { 12 } else if record[2] & 0x40 != 0 { 10 } else { 8 };
    Some(format!("av01.{profile}.{level:02}{tier}.{depth:02}"))
}

/// VP9 from a VPCodecConfigurationRecord (the payload of `vpcC` after its version and flags):
/// "vp09.PP.LL.DD".
pub fn vp9(record: &[u8]) -> Option<String> {
    if record.len() < 3 {
        return None;
    }
    Some(format!("vp09.{:02}.{:02}.{:02}", record[0], record[1], record[2] >> 4))
}

/// VP9 from a key frame's own header (Matroska carries no record): the profile and, for the
/// high-bit-depth profiles, the bit depth; the level is not in the stream (10 = any).
pub fn vp9_from_frame(frame: &[u8]) -> String {
    let mut profile = 0u8;
    let mut depth = 8u8;
    if let Some(&b) = frame.first() {
        // frame_marker (2 bits) profile_low_bit profile_high_bit [reserved_zero] show_existing_frame ...
        if b >> 6 == 2 {
            profile = ((b >> 5) & 1) | (((b >> 4) & 1) << 1);
            if profile >= 2 {
                // (profile 3 has a reserved bit first) show_existing_frame, frame_type, show_frame,
                // error_resilient_mode, then the 24-bit sync code, then ten_or_twelve_bit
                let skip = if profile == 3 { 5 } else { 4 };
                let bit = 4 + skip + 24;
                if let Some(&x) = frame.get(bit / 8) {
                    depth = if (x >> (7 - bit % 8)) & 1 == 1 { 12 } else { 10 };
                }
            }
        }
    }
    format!("vp09.{profile:02}.10.{depth:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings() {
        // High profile, level 4.0
        assert_eq!(avc(&[1, 0x64, 0x00, 0x28, 0xff]).as_deref(), Some("avc1.640028"));
        assert_eq!(avc(&[0, 1, 2, 3]), None);
        // Main profile, main tier, level 4 (120), compat 0x60000000, constraint 0x90
        let mut h = vec![1u8, 0x01, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 120];
        assert_eq!(hevc(&h, "hvc1").as_deref(), Some("hvc1.1.6.L120.90"));
        h[1] = 0x22; // high tier, Main 10
        h[6] = 0;
        assert_eq!(hevc(&h, "hev1").as_deref(), Some("hev1.2.6.H120"));
        // Main profile, level 4.0 (idx 8), main tier, 8 bit; then 10 bit, high tier
        assert_eq!(av1(&[0x81, 0x08, 0x0c, 0x00]).as_deref(), Some("av01.0.08M.08"));
        assert_eq!(av1(&[0x81, 0x0d, 0xcc, 0x00]).as_deref(), Some("av01.0.13H.10"));
        assert_eq!(vp9(&[0, 40, 0x80, 1, 1, 1]).as_deref(), Some("vp09.00.40.08"));
        assert_eq!(vp9(&[2, 41, 0xa0, 9, 16, 9]).as_deref(), Some("vp09.02.41.10"));
        // a profile 0 key frame: marker 10, profile bits 00
        assert_eq!(vp9_from_frame(&[0x82, 0x49, 0x83, 0x42]), "vp09.00.10.08");
        assert_eq!(vp9_from_frame(&[]), "vp09.00.10.08");
    }
}
