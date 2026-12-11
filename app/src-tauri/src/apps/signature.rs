//! The check of a downloaded file against the pinned public key: the `.sig` of a release is the
//! minisign signature the Tauri CLI wrote, base64 encoded; the key is `plugins.updater.pubkey`.

use base64::Engine;
use minisign_verify::{PublicKey, Signature};

fn text(b64: &str) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("base64: {e}"))?;
    String::from_utf8(bytes).map_err(|_| "not text".to_string())
}

/// Ok when `sig_b64` is a valid signature of `data` made with the key `pubkey_b64`.
pub fn verify(pubkey_b64: &str, sig_b64: &str, data: &[u8]) -> Result<(), String> {
    let key = PublicKey::decode(&text(pubkey_b64)?).map_err(|e| format!("public key: {e}"))?;
    let sig = Signature::decode(&text(sig_b64)?).map_err(|e| format!("signature: {e}"))?;
    key.verify(data, &sig, true).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::catalog::ENTRIES;

    #[test]
    fn the_pinned_keys_are_valid() {
        for e in &ENTRIES {
            let key = PublicKey::decode(&text(e.pubkey).unwrap());
            assert!(key.is_ok(), "{}", e.id);
        }
    }

    #[test]
    fn garbage_is_refused() {
        let key = ENTRIES[0].pubkey;
        assert!(verify(key, "not base64!", b"x").is_err());
        assert!(verify(key, "aGVsbG8=", b"x").is_err());
        assert!(verify("aGVsbG8=", "aGVsbG8=", b"x").is_err());
    }

    /// A real release: `PINOHUB_SIGN_FIXTURE=<folder with fixplor_<v>_amd64.deb and its .sig> cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn a_real_release_passes_only_with_its_own_key() {
        let dir = std::path::PathBuf::from(
            std::env::var("PINOHUB_SIGN_FIXTURE").expect("PINOHUB_SIGN_FIXTURE"),
        );
        let deb = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "deb"))
            .unwrap();
        let data = std::fs::read(&deb).unwrap();
        let sig = std::fs::read_to_string(format!("{}.sig", deb.display())).unwrap();
        let fixplor = crate::apps::catalog::by_id("fixplor").unwrap();
        let disnans = crate::apps::catalog::by_id("disnans").unwrap();
        assert_eq!(verify(fixplor.pubkey, &sig, &data), Ok(()));
        assert!(verify(disnans.pubkey, &sig, &data).is_err());
        let mut tampered = data.clone();
        tampered[100] ^= 1;
        assert!(verify(fixplor.pubkey, &sig, &tampered).is_err());
    }
}
