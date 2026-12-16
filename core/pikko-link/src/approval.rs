//! The phone's hardware approval key: checks that an approve or decline was
//! signed on the phone that was paired, for this question, this answer.
//!
//! The signed message is the UTF-8 text
//! `plutos-answer:v2:<room hex>:<question uuid>:<approve|decline>`. The
//! signature is ECDSA P-256 over SHA-256 of that text, DER-encoded, base64.
//! The key is the 65-byte uncompressed SEC1 point, base64.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use uuid::Uuid;

/// The longest signature text (base64 of DER) a phone may send.
pub const MAX_SIG_CHARS: usize = 200;

/// The refusal for an answer whose signature is missing or does not check.
pub const COULD_NOT_CHECK: &str = "That answer couldn't be checked. Try again.";

/// The exact bytes the phone signs.
pub fn message(room: &str, id: Uuid, yes: bool) -> String {
    format!(
        "plutos-answer:v2:{room}:{id}:{}",
        if yes { "approve" } else { "decline" }
    )
}

/// Reads a phone's approval key (base64, 65-byte uncompressed point). `None`
/// for anything else, including bytes that are not a point on the curve.
pub fn parse_key(public_b64: &str) -> Option<VerifyingKey> {
    if public_b64.len() > 128 {
        return None;
    }
    let bytes = STANDARD.decode(public_b64).ok()?;
    if bytes.len() != 65 || bytes[0] != 0x04 {
        return None;
    }
    VerifyingKey::from_sec1_bytes(&bytes).ok()
}

/// True only if `sig_b64` is the phone's signature over this exact answer.
pub fn verify(public_b64: &str, room: &str, id: Uuid, yes: bool, sig_b64: &str) -> bool {
    if sig_b64.len() > MAX_SIG_CHARS {
        return false;
    }
    let Some(key) = parse_key(public_b64) else {
        return false;
    };
    let Ok(der) = STANDARD.decode(sig_b64) else {
        return false;
    };
    let Ok(sig) = Signature::from_der(&der) else {
        return false;
    };
    key.verify(message(room, id, yes).as_bytes(), &sig).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::SigningKey;
    use p256::ecdsa::signature::Signer;

    fn key_b64(k: &SigningKey) -> String {
        STANDARD.encode(k.verifying_key().to_encoded_point(false).as_bytes())
    }

    fn sign(k: &SigningKey, room: &str, id: Uuid, yes: bool) -> String {
        let s: Signature = k.sign(message(room, id, yes).as_bytes());
        STANDARD.encode(s.to_der().as_bytes())
    }

    #[test]
    fn message_is_exact() {
        let id = Uuid::parse_str("123e4567-e89b-12d3-a456-426614174000").unwrap();
        assert_eq!(
            message("ab01", id, true),
            "plutos-answer:v2:ab01:123e4567-e89b-12d3-a456-426614174000:approve"
        );
        assert!(message("ab01", id, false).ends_with(":decline"));
    }

    #[test]
    fn the_right_signature_checks_and_nothing_else_does() {
        let k = SigningKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        let other = SigningKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        let (room, id) = ("00ff", Uuid::new_v4());
        let sig = sign(&k, room, id, true);
        let pk = key_b64(&k);
        assert!(verify(&pk, room, id, true, &sig));
        assert!(!verify(&pk, room, id, false, &sig), "flipped answer");
        assert!(!verify(&pk, room, Uuid::new_v4(), true, &sig), "other id");
        assert!(!verify(&pk, "00fe", id, true, &sig), "other room");
        assert!(!verify(&key_b64(&other), room, id, true, &sig), "other key");
        assert!(!verify(&pk, room, id, true, "!!not base64!!"));
        assert!(!verify(&pk, room, id, true, ""));
        assert!(!verify(&pk, room, id, true, &"A".repeat(300)));
        assert!(!verify("garbage", room, id, true, &sig));
        assert!(!verify("", room, id, true, &sig));
    }

    #[test]
    fn keys_that_are_not_points_are_refused() {
        let k = SigningKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        assert!(parse_key(&key_b64(&k)).is_some());
        assert!(
            parse_key(&STANDARD.encode([4u8; 65])).is_none(),
            "not on the curve"
        );
        assert!(parse_key(&STANDARD.encode([0u8; 65])).is_none());
        assert!(
            parse_key(&STANDARD.encode([4u8; 64])).is_none(),
            "wrong length"
        );
        assert!(
            parse_key(&STANDARD.encode(k.verifying_key().to_encoded_point(true).as_bytes()))
                .is_none(),
            "compressed"
        );
        assert!(parse_key(&"A".repeat(1000)).is_none());
    }
}
