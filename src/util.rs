#[inline]
pub(crate) fn find_percent(bytes: &[u8]) -> Option<usize> {
    #[cfg(feature = "memchr")]
    {
        memchr::memchr(b'%', bytes)
    }
    #[cfg(not(feature = "memchr"))]
    {
        bytes.iter().position(|&b| b == b'%')
    }
}

/// Lookup table: byte → hex nibble value (`0..=15`), or `0xFF` for non-hex bytes.
pub(crate) static HEX_VAL: [u8; 256] = build_hex_val();

const fn build_hex_val() -> [u8; 256] {
    let mut t = [0xFFu8; 256];
    let mut i = 0u16;
    while i < 256 {
        let b = i as u8;
        t[i as usize] = match b {
            b'0'..=b'9' => b - b'0',
            b'A'..=b'F' => b - b'A' + 10,
            b'a'..=b'f' => b - b'a' + 10,
            _ => 0xFF,
        };
        i += 1;
    }
    t
}
