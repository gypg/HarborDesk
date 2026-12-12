use crate::{Error, Result};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use sha2::{Digest, Sha256, Sha512};
pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}
pub fn b64_standard(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}
pub fn unb64(s: &str) -> Result<Vec<u8>> {
    if s.is_empty() || s.len() > 262144 {
        return Err(Error::InvalidToken);
    }
    URL_SAFE_NO_PAD.decode(s).map_err(|_| Error::InvalidToken)
}
pub fn digest(s: &[u8], sha512: bool) -> Vec<u8> {
    if sha512 {
        Sha512::digest(s).to_vec()
    } else {
        Sha256::digest(s).to_vec()
    }
}
pub fn challenge(s: &str) -> String {
    b64(&digest(s.as_bytes(), false))
}
pub fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for (i, x) in a.iter().enumerate() {
        diff |= (x ^ b.get(i).copied().unwrap_or(0)) as usize;
    }
    diff == 0
}
#[cfg(windows)]
pub fn random(n: usize) -> Result<Vec<u8>> {
    use windows_sys::Win32::Security::Cryptography::*;
    if n > 4096 {
        return Err(Error::InvalidCommand);
    }
    let mut bytes = vec![0; n];
    if unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            n as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } < 0
    {
        return Err(Error::ServiceUnavailable);
    }
    Ok(bytes)
}
#[cfg(not(windows))]
pub fn random(_: usize) -> Result<Vec<u8>> {
    Err(Error::ServiceUnavailable)
}
pub fn uuid() -> Result<String> {
    let mut b = random(16)?;
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

#[cfg(windows)]
pub fn verify_rsa(n: &[u8], e: &[u8], message: &[u8], signature: &[u8], sha512: bool) -> bool {
    use windows_sys::Win32::Security::Cryptography::*;
    if n.len() < 256
        || n.len() > 1024
        || n[0] < 128
        || e.is_empty()
        || e.len() > 8
        || signature.len() != n.len()
    {
        return false;
    }
    unsafe {
        let mut alg = std::ptr::null_mut();
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_RSA_ALGORITHM, std::ptr::null(), 0) < 0 {
            return false;
        }
        let header = [
            BCRYPT_RSAPUBLIC_MAGIC,
            (n.len() * 8) as u32,
            e.len() as u32,
            n.len() as u32,
            0,
            0,
        ];
        let mut blob = Vec::new();
        for x in header {
            blob.extend(x.to_le_bytes());
        }
        blob.extend(e);
        blob.extend(n);
        let mut key = std::ptr::null_mut();
        let imported = BCryptImportKeyPair(
            alg,
            std::ptr::null_mut(),
            BCRYPT_RSAPUBLIC_BLOB,
            &mut key,
            blob.as_ptr(),
            blob.len() as u32,
            0,
        ) >= 0;
        let result = if imported {
            let hash = digest(message, sha512);
            let pad = BCRYPT_PKCS1_PADDING_INFO {
                pszAlgId: if sha512 {
                    BCRYPT_SHA512_ALGORITHM
                } else {
                    BCRYPT_SHA256_ALGORITHM
                },
            };
            let status = BCryptVerifySignature(
                key,
                &pad as *const _ as _,
                hash.as_ptr(),
                hash.len() as u32,
                signature.as_ptr(),
                signature.len() as u32,
                BCRYPT_PAD_PKCS1,
            );
            BCryptDestroyKey(key);
            status >= 0
        } else {
            false
        };
        BCryptCloseAlgorithmProvider(alg, 0);
        result
    }
}
#[cfg(not(windows))]
pub fn verify_rsa(_: &[u8], _: &[u8], _: &[u8], _: &[u8], _: bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pkce_rfc7636_vector() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert!(unb64("_x").is_err());
        assert!(unb64("YQ==").is_err());
        assert!(constant_eq(b"state", b"state"));
        assert!(!constant_eq(b"state", b"stat"));
    }
}
