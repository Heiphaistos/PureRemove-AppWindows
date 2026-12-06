//! Couche post-quantique de la mise à jour (modèle commun, copié dans chaque appli Tauri).
//!
//! Le plugin Tauri vérifie l'installeur avec minisign (Ed25519). On ajoute une SECONDE signature, ML-DSA-65 (FIPS 204) :
//! `latest.json` porte un champ `pq_signature` = signature ML-DSA du message canonique ci-dessous (version, et pour chaque
//! plateforme : url + signature minisign de l'installeur). Une mise à jour n'est acceptée que si les DEUX tiennent : un
//! ordinateur quantique qui casserait Ed25519 ne peut pas forger de mise à jour (il changerait la signature minisign du
//! manifeste, donc invaliderait la signature ML-DSA). Signature faite en CI (scripts/sign-update-pq.mjs).
use base64::Engine;
use fips204::ml_dsa_65;
use fips204::traits::{SerDes, Verifier};
use serde_json::Value;

/// Clé publique ML-DSA-65 de cette appli (base64). La clé privée est le secret CI `UPDATE_SIGNING_KEY_PQ`.
const PUBLIC_KEY_B64: &str = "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";
/// Séparation de domaine : une signature d'une autre appli ou d'un autre usage ne passe pas.
const DOMAIN: &str = "forge update pq1|pureremove\n";

/// Message canonique signé : identique à scripts/sign-update-pq.mjs.
pub fn canonical_message(manifest: &Value) -> Option<String> {
    let version = manifest.get("version")?.as_str()?;
    let mut lines: Vec<String> = Vec::new();
    for (platform, entry) in manifest.get("platforms")?.as_object()? {
        lines.push(format!("{platform}|{}|{}", entry.get("url")?.as_str()?, entry.get("signature")?.as_str()?));
    }
    if lines.is_empty() {
        return None;
    }
    lines.sort();
    Some(format!("{DOMAIN}version:{version}\n{}\n", lines.join("\n")))
}

fn verify_with(public_key_b64: &str, message: &[u8], signature_b64: &str) -> Result<(), String> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let pk_bytes: [u8; ml_dsa_65::PK_LEN] = b64
        .decode(public_key_b64.trim())
        .map_err(|_| "clé publique post-quantique illisible".to_string())?
        .try_into()
        .map_err(|_| "clé publique post-quantique de mauvaise taille".to_string())?;
    let sig: [u8; ml_dsa_65::SIG_LEN] = b64
        .decode(signature_b64.trim())
        .map_err(|_| "signature post-quantique illisible".to_string())?
        .try_into()
        .map_err(|_| "signature post-quantique de mauvaise taille".to_string())?;
    let pk = ml_dsa_65::PublicKey::try_from_bytes(pk_bytes).map_err(|_| "clé publique post-quantique invalide".to_string())?;
    if pk.verify(message, &sig, &[]) { Ok(()) } else { Err("signature post-quantique invalide".to_string()) }
}

/// Vérifie le manifeste de mise à jour (tel que le plugin l'a reçu : `update.rawJson`) avec la clé embarquée.
pub fn verify_manifest(manifest: &Value) -> Result<(), String> {
    verify_manifest_with(PUBLIC_KEY_B64, manifest)
}

fn verify_manifest_with(public_key_b64: &str, manifest: &Value) -> Result<(), String> {
    let sig = manifest.get("pq_signature").and_then(Value::as_str).ok_or("signature post-quantique absente : mise à jour refusée")?;
    let message = canonical_message(manifest).ok_or("manifeste de mise à jour incomplet")?;
    verify_with(public_key_b64, message.as_bytes(), sig)
}

/// Vérifie un fichier isolé (ex. exe portable) : la signature couvre `DOMAIN + nom + SHA-256` (hex minuscule).
pub fn verify_file(name: &str, sha256_hex: &str, signature_b64: &str) -> Result<(), String> {
    let message = format!("{DOMAIN}file:{name}\nsha256:{}\n", sha256_hex.to_ascii_lowercase());
    verify_with(PUBLIC_KEY_B64, message.as_bytes(), signature_b64)
}

/// Commande Tauri : à appeler depuis le front AVANT de proposer ou de télécharger la mise à jour.
#[tauri::command]
pub fn update_verify_pq(raw: Value) -> Result<(), String> {
    verify_manifest(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fips204::traits::Signer;
    use serde_json::json;

    fn signed(manifest: &mut Value) -> String {
        let (pk, sk) = ml_dsa_65::try_keygen().unwrap();
        let msg = canonical_message(manifest).unwrap();
        let sig = sk.try_sign(msg.as_bytes(), &[]).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD;
        manifest["pq_signature"] = json!(b64.encode(sig));
        b64.encode(pk.into_bytes())
    }

    fn sample() -> Value {
        json!({ "version": "1.2.3", "notes": "x", "platforms": {
            "windows-x86_64": { "url": "https://example.test/a.exe", "signature": "SIGA" },
            "linux-x86_64": { "url": "https://example.test/a.AppImage", "signature": "SIGB" } } })
    }

    #[test]
    fn accepts_a_signed_manifest_and_ignores_extra_fields() {
        let mut m = sample();
        let pk = signed(&mut m);
        m["notes"] = json!("changed notes are not covered");
        assert!(verify_manifest_with(&pk, &m).is_ok());
    }

    #[test]
    fn refuses_tampering() {
        let mut m = sample();
        let pk = signed(&mut m);
        for edit in [
            |v: &mut Value| v["version"] = json!("9.9.9"),
            |v: &mut Value| v["platforms"]["windows-x86_64"]["url"] = json!("https://evil.test/a.exe"),
            |v: &mut Value| v["platforms"]["windows-x86_64"]["signature"] = json!("EVIL"),
            |v: &mut Value| { v["platforms"]["mac"] = json!({"url": "u", "signature": "s"}); },
        ] {
            let mut t = m.clone();
            edit(&mut t);
            assert!(verify_manifest_with(&pk, &t).is_err());
        }
    }

    #[test]
    fn refuses_missing_wrong_or_garbage_signature() {
        let mut m = sample();
        let pk = signed(&mut m);
        let mut none = m.clone();
        none.as_object_mut().unwrap().remove("pq_signature");
        assert!(verify_manifest_with(&pk, &none).is_err());
        let mut junk = m.clone();
        junk["pq_signature"] = json!("not base64 !!");
        assert!(verify_manifest_with(&pk, &junk).is_err());
        let mut other = sample();
        let other_pk = signed(&mut other);
        assert!(verify_manifest_with(&other_pk, &m).is_err(), "signature d'une autre clé");
    }

    #[test]
    fn shipped_key_rejects_a_test_signature() {
        let mut m = sample();
        signed(&mut m);
        assert!(verify_manifest(&m).is_err());
    }
}
