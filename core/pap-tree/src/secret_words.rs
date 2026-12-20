//! The words that say a field on an outside page holds a secret: a
//! password or another secret (a one-time code, a PIN, a recovery phrase),
//! or a card or bank number (design 2026-12-17, 6.5). The one list both
//! routes use: the helper's bridge reads it here, and the browser add-on
//! (`desktop/ui/src/lib/pap/outside.ts`) reads the same patterns from
//! `desktop/ui/src/lib/pap/secretWords.ts`, which [`ts_module`] writes (the
//! test `the_generated_typescript_is_current` checks it; run it with
//! `PAP_WRITE_GEN=1` to write it again).
//!
//! The patterns are JavaScript and fancy-regex alike. In a pattern, `<` and
//! `>` mark where a word must start and end: for the secret words, at
//! anything but a letter of any script; for the card words, at anything but
//! a Latin letter, so "card_cvc" and "ccExp" count.

use std::sync::LazyLock;

use fancy_regex::Regex;
use unicode_normalization::UnicodeNormalization;

/// Words that name a password or another secret a field holds, in English
/// and the languages Plutos's risk words ship (`risk_words.rs`).
/// Latin-script words marked `<` `>` must stand alone as a word ("pin",
/// not "spinner"); the others count anywhere ("user_password",
/// "loginPasswd"). Words are compared in NFKC, in lower case.
pub const SECRET_WORDS: &[&str] = &[
    // English
    "passw(or)?d",
    "pwd",
    "passcode",
    "pass.?phrase",
    "secret(?!ar)",
    "<otp>",
    "<totp>",
    "<2fa>",
    "<mfa>",
    "one.?time.?(code|pass)",
    "verification.?code",
    "auth(entication|enticator)?.?code",
    "security.?(answer|key)",
    "recovery.?(code|phrase|key)",
    "backup.?code",
    "seed.?phrase",
    "private.?key",
    "<pin>",
    // Czech, Dutch, French, German, Indonesian and Malay, Italian, Polish,
    // Portuguese, Spanish, Turkish, Vietnamese
    "<hesl",
    "ověřovací.?kód",
    "overovaci.?kod",
    "wachtwoord",
    "verificatiecode",
    "toegangscode",
    "pincode",
    "mot.?de.?passe",
    "code.?secret",
    "code.?de.?v[ée]rification",
    "kennwort",
    "passwort",
    "geheimzahl",
    "geheimcode",
    "best[äa]e?tigungscode",
    "sicherheitscode",
    "kata.?sandi",
    "kata.?laluan",
    "<sandi>",
    "kode.?verifikasi",
    "kod.?pengesahan",
    "codice.?segreto",
    "codice.?di.?verifica",
    "parola.?d.?ordine",
    "has[łl]o",
    "kod.?weryfikacyjny",
    "senha",
    "palavra.?passe",
    "c[óo]digo.?de.?verifica[çc][ãa]o",
    "contrase[ñn]a",
    "clave.?de.?acceso",
    "c[óo]digo.?de.?verificaci[óo]n",
    "[şs]ifre",
    "<parola>(?!.?chiave)",
    "do[ğg]rulama.?kodu",
    "m[ậa]t.?kh[ẩa]u",
    "m[ãa].?x[áa]c.?(minh|nh[ậa]n)",
    // Russian and Ukrainian, Arabic, Persian, Hindi, Bengali, Tamil, Thai,
    // Chinese, Japanese, Korean
    "пароль",
    "код.?подтверждения",
    "код.?підтвердження",
    "كلمة.?المرور",
    "كلمة.?السر",
    "رمز.?التحقق",
    "الرقم.?السري",
    "رمز.?عبور",
    "گذرواژه",
    "کلمه.?عبور",
    "पासवर्ड",
    "ओटीपी",
    "পাসওয়ার্ড",
    "கடவுச்சொல்",
    "รหัสผ่าน",
    "密码",
    "密碼",
    "验证码",
    "驗證碼",
    "口令",
    "パスワード",
    "暗証番号",
    "認証コード",
    "確認コード",
    "비밀번호",
    "암호",
    "인증.?번호",
    "인증.?코드",
];

/// Names, ids and labels of card and bank fields, in the words pages use.
/// A word ends at anything but a Latin letter, so "card_cvc" and "ccExp"
/// count.
pub const CARD_WORDS: &[&str] = &[
    "card.?(number|no|num)",
    "cc.?(num|number|no|exp|csc|cvv|cvc)",
    "(credit|debit).?card",
    "<pan>",
    "<c(vc|vv|vn|sc|id)2?>",
    "security.?code",
    "card.?(code|verification)",
    "<expir(y|ation|es)",
    "<exp.?(date|month|year|mm|yy)",
    "<exp>",
    r"<mm\s*/?\s*yy",
    "<iban>",
    "(account|acct).?(number|no|num)",
    "routing.?(number|no|num)",
    "sort.?code",
    "<pin>",
    "<pin.?(code|number|no)",
];

/// A field's `autocomplete` that names a card's parts.
pub const CARD_AUTOCOMPLETE: &str = r"\bcc-(number|exp|exp-month|exp-year|csc)\b";

/// `words` as one pattern, `<` and `>` as look-arounds for `letter`.
fn joined(words: &[&str], letter: &str) -> String {
    words
        .join("|")
        .replace('<', &format!("(?<!{letter})"))
        .replace('>', &format!("(?!{letter})"))
}

/// [`SECRET_WORDS`] as one pattern (flags `iu` in JavaScript).
pub fn secret_words_source() -> String {
    joined(SECRET_WORDS, r"[\p{L}]")
}

/// [`CARD_WORDS`] as one pattern (flag `i` in JavaScript).
pub fn card_words_source() -> String {
    joined(CARD_WORDS, "[a-z]")
}

fn compiled(source: &str) -> Option<Regex> {
    Regex::new(&format!("(?i){source}")).ok()
}

static SECRET: LazyLock<Option<Regex>> = LazyLock::new(|| compiled(&secret_words_source()));
static CARD: LazyLock<Option<Regex>> = LazyLock::new(|| compiled(&card_words_source()));
static CARD_AUTO: LazyLock<Option<Regex>> = LazyLock::new(|| compiled(CARD_AUTOCOMPLETE));

/// Whether `pattern` is found in `text`, in NFKC and lower case. A pattern
/// that didn't compile, or a match that ran out of steps, finds it: when
/// in doubt, a field is secret.
fn found(pattern: &LazyLock<Option<Regex>>, text: &str) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    let folded: String = text.nfkc().collect::<String>().to_lowercase();
    match pattern.as_ref() {
        Some(re) => re.is_match(&folded).unwrap_or(true),
        None => true,
    }
}

/// Whether `text` (a field's name, label, placeholder, autocomplete, id or
/// the words around it) names a password or another secret.
pub fn names_secret(text: &str) -> bool {
    found(&SECRET, text)
}

/// Whether `text` names a card or bank field's part.
pub fn names_card_field(text: &str) -> bool {
    found(&CARD, text)
}

/// Whether a field's `autocomplete` asks for a card's parts.
pub fn card_autocomplete(text: &str) -> bool {
    found(&CARD_AUTO, text)
}

/// `s` as a JavaScript string literal.
#[cfg(test)]
fn js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `desktop/ui/src/lib/pap/secretWords.ts`: the patterns as the add-on takes
/// them.
#[cfg(test)]
pub fn ts_module() -> String {
    format!(
        "// Generated from core/pap-tree/src/secret_words.rs (its test \
         the_generated_typescript_is_current\n\
         // writes it with PAP_WRITE_GEN=1). Do not edit this file manually.\n\
         \n\
         /** Words that name a password or another secret a field holds (flags \"iu\"). */\n\
         export const SECRET_WORDS_SOURCE = {};\n\
         \n\
         /** Words that name a card or bank field's part (flag \"i\"). */\n\
         export const CARD_WORDS_SOURCE = {};\n\
         \n\
         /** A field's autocomplete that asks for a card's parts (flag \"i\"). */\n\
         export const CARD_AUTOCOMPLETE_SOURCE = {};\n",
        js_string(&secret_words_source()),
        js_string(&card_words_source()),
        js_string(CARD_AUTOCOMPLETE),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_patterns_compile() {
        assert!(SECRET.is_some());
        assert!(CARD.is_some());
        assert!(CARD_AUTO.is_some());
    }

    #[test]
    fn secret_words_name_passwords_and_codes() {
        for yes in [
            "Password",
            "user_password",
            "loginPasswd",
            "PIN",
            "Enter your PIN:",
            "One-time code",
            "2FA",
            "Recovery phrase",
            "Contraseña",
            "Mot de passe",
            "Kennwort",
            "пароль",
            "パスワード",
            "비밀번호",
            "密码",
            "ＰＡＳＳＷＯＲＤ",
            "current-password",
        ] {
            assert!(names_secret(yes), "{yes}");
        }
        for no in [
            "Search",
            "spinner",
            "Secretary",
            "Notes",
            "Email",
            "Card number",
            "",
            "parola chiave",
        ] {
            assert!(!names_secret(no), "{no}");
        }
    }

    #[test]
    fn card_words_name_card_fields() {
        for yes in [
            "Card number",
            "card_cvc",
            "ccExp",
            "CVV",
            "Expiry",
            "MM / YY",
            "IBAN",
            "Account number",
        ] {
            assert!(names_card_field(yes), "{yes}");
        }
        for no in ["Notes", "Search", "Expected", "Company", "panel"] {
            assert!(!names_card_field(no), "{no}");
        }
        assert!(card_autocomplete("cc-number"));
        assert!(card_autocomplete("billing cc-exp"));
        assert!(!card_autocomplete("email"));
    }

    #[test]
    fn the_generated_typescript_is_current() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../desktop/ui/src/lib/pap/secretWords.ts");
        let want = ts_module();
        if std::env::var_os("PAP_WRITE_GEN").is_some() {
            std::fs::write(&path, &want).expect("write the generated TypeScript");
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            have == want,
            "{} is not current: run `PAP_WRITE_GEN=1 cargo test -p pap-tree \
             the_generated_typescript_is_current`. It should read:\n{want}",
            path.display()
        );
    }
}
