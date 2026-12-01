use crate::error::{Result, TweakError};
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Security::Cryptography::{
    BCryptHash, BCryptOpenAlgorithmProvider, BCRYPT_ALG_HANDLE,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_SHA256_ALGORITHM,
};

struct CachedAlgHandle(usize);

static SHA256_ALG_HANDLE: OnceLock<CachedAlgHandle> = OnceLock::new();

fn get_sha256_alg_handle() -> Result<BCRYPT_ALG_HANDLE> {
    if let Some(cached) = SHA256_ALG_HANDLE.get() {
        return Ok(BCRYPT_ALG_HANDLE(cached.0 as *mut core::ffi::c_void));
    }
    unsafe {
        let mut alg_handle = BCRYPT_ALG_HANDLE::default();
        let status = BCryptOpenAlgorithmProvider(
            &mut alg_handle,
            BCRYPT_SHA256_ALGORITHM,
            PCWSTR::null(),
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        );
        if status.is_err() {
            return Err(TweakError::Profile(format!(
                "Failed to open BCrypt SHA-256 algorithm provider: {:?}",
                status
            )));
        }
        let raw = alg_handle.0 as usize;
        if SHA256_ALG_HANDLE.set(CachedAlgHandle(raw)).is_err() {
            let _ =
                windows::Win32::Security::Cryptography::BCryptCloseAlgorithmProvider(alg_handle, 0);
            let existing = SHA256_ALG_HANDLE
                .get()
                .expect("SHA256_ALG_HANDLE must be initialized");
            return Ok(BCRYPT_ALG_HANDLE(existing.0 as *mut core::ffi::c_void));
        }
        Ok(alg_handle)
    }
}

/// Computes SHA-256 hex digest for given binary data using Windows native CNG (BCrypt)
pub fn compute_sha256(data: &[u8]) -> Result<String> {
    if data.len() > u32::MAX as usize {
        return Err(TweakError::Profile(
            "Input buffer exceeds maximum BCrypt SHA-256 size (4 GiB).".to_string(),
        ));
    }

    unsafe {
        let alg_handle = get_sha256_alg_handle()?;
        let mut hash_output = [0u8; 32];
        let hash_status = BCryptHash(alg_handle, None, data, &mut hash_output);

        if hash_status.is_err() {
            return Err(TweakError::Profile(format!(
                "Failed to compute BCrypt SHA-256 hash: {:?}",
                hash_status
            )));
        }

        const HEX_CHARS: &[u8; 16] = b"0123456789abcdef";
        let mut hex = String::with_capacity(64);
        for byte in hash_output {
            hex.push(HEX_CHARS[(byte >> 4) as usize] as char);
            hex.push(HEX_CHARS[(byte & 0x0f) as usize] as char);
        }
        Ok(hex)
    }
}

/// Constant-time case-insensitive comparison of two 64-character ASCII hex digests
pub fn constant_time_hex_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x.to_ascii_lowercase() ^ y.to_ascii_lowercase();
    }
    diff == 0
}

/// Verifies whether data matches an expected SHA-256 hex digest (tolerant of optional case-insensitive "sha256:" prefix)
pub fn verify_sha256(data: &[u8], expected_hex: &str) -> bool {
    compute_sha256(data).is_ok_and(|digest| verify_digest_matches(&digest, expected_hex))
}

pub(crate) fn verify_digest_matches(digest: &str, expected_hex: &str) -> bool {
    let expected = expected_hex.trim();
    let target = match expected.split_once(':') {
        Some((prefix, hex)) if prefix.eq_ignore_ascii_case("sha256") => hex.trim(),
        _ => expected,
    };
    target.len() == 64
        && target.bytes().all(|b| b.is_ascii_hexdigit())
        && constant_time_hex_eq(digest, target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sha256_standard_vectors() {
        // Empty string
        let empty_hash = compute_sha256(b"").unwrap();
        assert_eq!(
            empty_hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert!(verify_sha256(b"", &empty_hash));
        assert!(verify_sha256(b"", &format!("sha256:{}", empty_hash)));
        assert!(verify_sha256(
            b"",
            &format!("SHA256:{}", empty_hash.to_uppercase())
        ));
        assert!(!verify_sha256(b"", "sha256:"));
        assert!(!verify_sha256(b"", ""));
        assert!(!verify_sha256(b"", "غير صالح"));

        // "hello"
        let hello_hash = compute_sha256(b"hello").unwrap();
        assert_eq!(
            hello_hash,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert!(verify_sha256(b"hello", &hello_hash));
        assert!(!verify_sha256(b"world", &hello_hash));
    }
}
