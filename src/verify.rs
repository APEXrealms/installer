use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};

/// Official APEXrealms Ed25519 public key (matching backend/keys/public.pem)
const APEX_PUBLIC_KEY_BYTES: [u8; 32] = [
    0xc9, 0x99, 0x14, 0xdc, 0x3d, 0x0a, 0xc3, 0x19, 0x25, 0x4c, 0x4f, 0x2c, 0x04, 0xf9, 0x9a, 0xcb,
    0x17, 0x50, 0x9d, 0xf9, 0xa7, 0x1f, 0x8a, 0xd2, 0xea, 0x93, 0x85, 0xb8, 0x9e, 0x93, 0xed, 0x29,
];

/// Verifies `APEX_LAUNCHER_UPDATE_V1|<version>|<sha256_lower>|<size>` using Ed25519.
pub fn verify_launcher_signature(
    version: &str,
    sha256_hex: &str,
    size: u64,
    signature_b64: &str,
) -> Result<(), String> {
    let clean_sha = sha256_hex.trim().to_ascii_lowercase();
    if clean_sha.len() != 64 || !clean_sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("بصمة SHA-256 في إعدادات التحديث غير صالحة".to_string());
    }
    if version.trim().is_empty() || size == 0 {
        return Err("بيانات إصدار أو حجم اللانشر ناقصة في config.json".to_string());
    }

    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .map_err(|_| "توقيع التحديث الرقمي غير صالح (Base64)".to_string())?;

    let sig = Signature::from_slice(&sig_bytes)
        .map_err(|_| "طول التوقيع الرقمي Ed25519 غير صحيح".to_string())?;

    let key = VerifyingKey::from_bytes(&APEX_PUBLIC_KEY_BYTES)
        .map_err(|_| "فشل تهيئة المفتاح العام Ed25519".to_string())?;

    let payload = format!("APEX_LAUNCHER_UPDATE_V1|{}|{}|{}", version.trim(), clean_sha, size);

    key.verify(payload.as_bytes(), &sig)
        .map_err(|_| "فشل التحقق من التوقيع الرقمي (Ed25519)! تم إيقاف التثبيت لحمايتك.".to_string())
}

/// Strict host allowlist: release builds enforce HTTPS-only official APEXrealms domains.
pub fn is_trusted_download_url(raw_url: &str) -> bool {
    let lower = raw_url.trim().to_ascii_lowercase();
    let (is_https, rest) = if let Some(r) = lower.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = lower.strip_prefix("http://") {
        (false, r)
    } else {
        return false;
    };

    #[cfg(not(debug_assertions))]
    if !is_https {
        return false;
    }

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => return false,
    };

    let host = authority.split(':').next().unwrap_or("");
    let allowed = if is_https {
        matches!(
            host,
            "apexrealms.com"
                | "play.apexrealms.com"
                | "github.com"
                | "objects.githubusercontent.com"
                | "release-assets.githubusercontent.com"
        )
    } else {
        #[cfg(debug_assertions)]
        {
            matches!(host, "localhost" | "127.0.0.1")
        }
        #[cfg(not(debug_assertions))]
        {
            false
        }
    };
    if !allowed {
        return false;
    }

    let path_only = path_and_query.split('?').next().unwrap_or("");
    path_only.ends_with(".exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_real_signed_release() {
        let res = verify_launcher_signature(
            "3.0.16",
            "74ea5b7b8f37656968cfddbc72a4249ea47d8fc3711ecb2784e57a0a6aad0d17",
            174730704,
            "WNlcERDBtIHUhVGUAs6G036FPbVMXgYjiFsT3jVCk8h8+Yr7jf2P9VzJusFbELCs3nKAYIaBVYG7FNaPI4MfDw==",
        );
        assert!(res.is_ok(), "Real Ed25519 signature must verify: {:?}", res);
    }

    #[test]
    fn rejects_tampered_hash() {
        let res = verify_launcher_signature(
            "3.0.16",
            "0000000000000000000000000000000000000000000000000000000000000000",
            174730704,
            "WNlcERDBtIHUhVGUAs6G036FPbVMXgYjiFsT3jVCk8h8+Yr7jf2P9VzJusFbELCs3nKAYIaBVYG7FNaPI4MfDw==",
        );
        assert!(res.is_err());
    }

    #[test]
    fn host_allowlist_works() {
        assert!(is_trusted_download_url("https://apexrealms.com/downloads/APEXrealms_Setup_3.0.16.exe"));
        assert!(is_trusted_download_url("https://play.apexrealms.com/downloads/APEXrealms_Setup_3.0.16.exe"));
        assert!(!is_trusted_download_url("http://apexrealms.com/downloads/APEXrealms_Setup_3.0.16.exe"));
        assert!(!is_trusted_download_url("https://evil.com/downloads/APEXrealms_Setup_3.0.16.exe"));
        assert!(!is_trusted_download_url("https://apexrealms.com/downloads/not_exe.zip"));
    }
}
