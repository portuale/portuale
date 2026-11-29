//! Gzip decoding in process, for compressed Manifests.

use std::io::Read;

/// Decodes gzip data, concatenated members included.
pub fn decode(raw: &[u8]) -> Result<Vec<u8>, std::io::Error> {
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(raw).read_to_end(&mut out)?;
    Ok(out)
}

/// Encodes data as one gzip member; the same input gives the same bytes.
pub fn encode(raw: &[u8]) -> Result<Vec<u8>, std::io::Error> {
    use std::io::Write;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(raw)?;
    enc.finish()
}
