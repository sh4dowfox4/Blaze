//! Small shared helpers for validating image payloads.

/// Detects a supported icon/avatar format from its magic bytes.
///
/// Returns the file extension (`png`, `jpg`, `gif` or `webp`) when the payload
/// starts with a known image signature.
pub fn detect_image_extension(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        bytes if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Some("png"),
        bytes if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") => Some("gif"),
        bytes if bytes.starts_with(&[0xff, 0xd8, 0xff]) => Some("jpg"),
        bytes if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" => {
            Some("webp")
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_image_signatures() {
        assert_eq!(
            detect_image_extension(b"\x89PNG\r\n\x1a\nrest"),
            Some("png")
        );
        assert_eq!(detect_image_extension(b"GIF89aframe"), Some("gif"));
        assert_eq!(
            detect_image_extension(&[0xff, 0xd8, 0xff, 0xe0]),
            Some("jpg")
        );
        assert_eq!(
            detect_image_extension(b"RIFF\x10\x00\x00\x00WEBPmore"),
            Some("webp")
        );
        assert_eq!(detect_image_extension(b"not an image"), None);
        assert_eq!(detect_image_extension(b""), None);
    }
}
