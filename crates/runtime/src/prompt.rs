use base64::{Engine, engine::general_purpose::STANDARD};
use omuvo_protocol::{ErrorCode, MAX_IMAGE_BYTES, MAX_IMAGE_DIMENSION};

use crate::{public_error, state::Result};

pub(crate) fn validate_png(encoded: &str) -> Result<()> {
    let invalid = || public_error(ErrorCode::InvalidRequest);
    if encoded.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
        return Err(public_error(ErrorCode::ResourceExhausted));
    }
    let image = STANDARD.decode(encoded).map_err(|_| invalid())?;
    if image.len() > MAX_IMAGE_BYTES {
        return Err(public_error(ErrorCode::ResourceExhausted));
    }
    if !image.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR") || image.len() < 33 {
        return Err(invalid());
    }
    for field in [16..20, 20..24] {
        let dimension = u32::from_be_bytes(image[field].try_into().expect("four-byte dimension"));
        if !(1..=MAX_IMAGE_DIMENSION as u32).contains(&dimension) {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_validation_rejects_noncanonical_header_or_excess_bytes() {
        let mut image = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        image.extend_from_slice(&2048u32.to_be_bytes());
        image.extend_from_slice(&2048u32.to_be_bytes());
        image.resize(MAX_IMAGE_BYTES, 0);
        let canonical = STANDARD.encode(&image);
        assert!(validate_png(&canonical).is_ok());
        assert_eq!(
            validate_png(canonical.trim_end_matches('='))
                .unwrap_err()
                .code,
            ErrorCode::InvalidRequest
        );
        image.push(0);
        assert_eq!(
            validate_png(&STANDARD.encode(&image)).unwrap_err().code,
            ErrorCode::ResourceExhausted
        );
        image.truncate(32);
        assert_eq!(
            validate_png(&STANDARD.encode(&image)).unwrap_err().code,
            ErrorCode::InvalidRequest
        );
    }
}
