use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha1::{Digest, Sha1};

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Encodes bytes as lowercase hexadecimal without temporary allocations.
pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX_DIGITS[(byte >> 4) as usize] as char);
        out.push(HEX_DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn is_sha1(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn sha1_bytes(data: &[u8]) -> String {
    hex_encode(&Sha1::digest(data))
}

pub fn sha1_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha1::new();
    // Stack buffer: avoids a heap allocation for every hash check.
    let mut buf = [0_u8; 64 * 1024];
    loop {
        match file.read(&mut buf)? {
            0 => return Ok(hex_encode(&hasher.finalize())),
            n => hasher.update(&buf[..n]),
        }
    }
}

/// Hashes a file on the blocking pool so async callers do not stall a runtime
/// worker while reading potentially large JARs.
pub async fn sha1_file_async(path: &Path) -> io::Result<String> {
    let path: PathBuf = path.to_path_buf();
    tokio::task::spawn_blocking(move || sha1_file(&path))
        .await
        .map_err(|error| io::Error::other(format!("hash worker failed: {error}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_hex_without_losing_leading_zeroes() {
        assert_eq!(hex_encode(&[0x00, 0x0f, 0xff]), "000fff");
        assert_eq!(hex_encode(&[]), "");
    }
}
