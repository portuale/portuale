//! A small RFC 4648 base64 codec for the protocol's byte payloads.
//!
//! The standard alphabet with required padding, so an encoder and a decoder
//! written elsewhere agree with this one. Input bytes are not kept in JSON as
//! numbers: `input` carries them as a base64 string.

/// The standard alphabet, `A` to `Z`, `a` to `z`, `0` to `9`, `+` and `/`.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Why a string is not base64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError;

impl std::fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("not valid base64")
    }
}

impl std::error::Error for DecodeError {}

/// Encode `bytes` with the standard alphabet and padding.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = u32::from(chunk.get(1).copied().unwrap_or(0));
        let third = u32::from(chunk.get(2).copied().unwrap_or(0));
        let value = (first << 16) | (second << 8) | third;
        out.push(ALPHABET[(value >> 18) as usize & 63] as char);
        out.push(ALPHABET[(value >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(value >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[value as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Decode `text`, which must use the standard alphabet and its padding.
///
/// # Errors
///
/// Returns [`DecodeError`] for a length that is not a multiple of four, a
/// character outside the alphabet, or padding that does not close the last
/// group.
pub fn decode(text: &str) -> Result<Vec<u8>, DecodeError> {
    let input = text.as_bytes();
    if !input.len().is_multiple_of(4) {
        return Err(DecodeError);
    }
    let groups = input.len() / 4;
    let mut out = Vec::with_capacity(groups * 3);
    for (index, group) in input.chunks(4).enumerate() {
        let last = index + 1 == groups;
        let mut values = [0u8; 4];
        let mut padding = 0;
        for (slot, byte) in group.iter().enumerate() {
            if *byte == b'=' {
                // Only the tail of the last group may pad, and once one
                // slot pads every later one does too.
                if !last || slot < 2 || (padding > 0 && slot != group.len() - 1) {
                    return Err(DecodeError);
                }
                padding += 1;
                continue;
            }
            if padding > 0 {
                return Err(DecodeError);
            }
            values[slot] = decode_char(*byte)?;
        }
        let value = (u32::from(values[0]) << 18)
            | (u32::from(values[1]) << 12)
            | (u32::from(values[2]) << 6)
            | u32::from(values[3]);
        out.push((value >> 16) as u8);
        if padding < 2 {
            out.push((value >> 8) as u8);
        }
        if padding < 1 {
            out.push(value as u8);
        }
    }
    // Refuse a non-canonical spelling, so one byte string has one encoding:
    // the last group's unused bits must be zero.
    if encode(&out) != text {
        return Err(DecodeError);
    }
    Ok(out)
}

/// The six-bit value of one alphabet byte.
fn decode_char(byte: u8) -> Result<u8, DecodeError> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(DecodeError),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The RFC 4648 section 10 vectors.
    const VECTORS: [(&str, &str); 7] = [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ];

    #[test]
    fn the_rfc_vectors_encode_and_decode() {
        for (plain, encoded) in VECTORS {
            assert_eq!(encode(plain.as_bytes()), encoded);
            assert_eq!(decode(encoded).unwrap(), plain.as_bytes());
        }
    }

    #[test]
    fn every_byte_value_round_trips() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(decode(&encode(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn padding_is_required_and_must_be_right() {
        assert!(decode("Zg").is_err());
        assert!(decode("Zg=").is_err());
        assert!(decode("Zg===").is_err());
        assert!(decode("Z===").is_err());
        assert!(decode("====").is_err());
        assert!(decode("Zm9v=").is_err());
        assert!(decode("Zg==Zg==").is_err());
    }

    #[test]
    fn bytes_outside_the_alphabet_are_refused() {
        assert!(decode("Zm9v!").is_err());
        assert!(decode("Zm 9v").is_err());
        assert!(decode("Zm9v\n").is_err());
        assert!(decode("Zm9\u{fffd}").is_err());
    }
}
