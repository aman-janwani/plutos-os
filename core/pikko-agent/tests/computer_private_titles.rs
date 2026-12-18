//! Private browser windows are known by their titles in every language the
//! browsers ship (`computer/private_titles.rs`), and ordinary windows in
//! those languages are not hidden.

use pikko_agent::computer::{
    Button, ComputerAction, Element, ElementId, NeverShow, Rect, Target, Verdict, judge, must_hide,
};

fn window(title: &str) -> Element {
    Element {
        id: ElementId("w".into()),
        role: "AXWindow".into(),
        name: String::new(),
        frame: Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        },
        secure: false,
        enabled: true,
        app_bundle: "firefox".into(),
        window_title: title.into(),
        default_button: false,
        default_button_unknown: false,
    }
}

#[test]
fn private_windows_are_hidden_in_other_languages() {
    let ns = NeverShow::default();
    for title in [
        // Firefox on Linux: "page — " then the brand and the words, in
        // the language's own order.
        "Recettes — Navigation privée de Mozilla Firefox",
        "Navigation privée de Mozilla Firefox",
        "Recetas — Mozilla Firefox Navegación privada",
        "Ricette — Mozilla Firefox Navigazione anonima",
        "Recepten — Mozilla Firefox-privénavigatie",
        "Przepisy — Mozilla Firefox — tryb prywatny",
        "Рецепты — Приватный просмотр Mozilla Firefox",
        "Recepty — Anonymní prohlížení Mozilly Firefox",
        "レシピ — Mozilla Firefox プライベートブラウジング",
        "食谱 — Mozilla Firefox 隐私浏览",
        "وصفات — Mozilla Firefox التصفح الخاص",
        "สูตร — การเรียกดูแบบส่วนตัวใน Mozilla Firefox",
        // A browser built on Firefox has its own name there.
        "Recettes — Navigation privée de LibreWolf",
        // Firefox on the Mac: the words alone after the page.
        "Recettes — Navigation privée",
        "Tarifler — Gizli Gezinti",
        // Chrome and Chromium: the window's accessible name.
        "Rezepte - Google Chrome (anonym)",
        "Recettes - Google Chrome (Navigation privée)",
        "Recetas - Chromium (incógnito)",
        "Рецепты – Google Chrome (инкогнито)",
        "レシピ - Google Chrome（シークレット モード）",
        "食谱 - Google Chrome（无痕）",
        "레시피 - Chrome (시크릿 모드)",
        "रेसिपी - Google Chrome (गुप्त)",
        // Brave and Opera.
        "Recettes - Brave (Navigation privée)",
        "Tarifler - Brave (Kişisel)",
        "Przepisy - Opera (prywatne)",
        "レシピ - Opera（プライベート）",
        // Safari.
        "Ricette, navigazione privata",
        "レシピ、プライベートブラウズ",
        "プライベートブラウズ",
        // Any capitals, marks for writing direction and odd spaces aside.
        "RECETTES — NAVIGATION PRIVÉE DE MOZILLA FIREFOX",
        "\u{200f}מתכונים — גלישה פרטית של \u{2068}Mozilla Firefox\u{2069}",
        "Recettes — Navigation\u{a0}privée de Mozilla Firefox",
    ] {
        assert!(ns.hides(&window(title)), "{title}");
        assert!(must_hide(&window(title), &ns), "{title}");
        let click = ComputerAction::Click {
            target: Target::Element(ElementId("w".into())),
            button: Button::Left,
            count: 1,
        };
        let screens = [window("").frame];
        assert!(
            matches!(
                judge(&click, Some(&window(title)), None, &screens, &ns),
                Verdict::Reject { .. }
            ),
            "{title}"
        );
    }
}

#[test]
fn ordinary_windows_in_those_languages_are_not_hidden() {
    let ns = NeverShow::default();
    for title in [
        "Recettes — Mozilla Firefox",
        "Recettes - Google Chrome",
        "Recettes - Google Chrome - Marie",
        "Rezepte – Mozilla Firefox",
        "レシピ — Mozilla Firefox",
        "食谱 - Google Chrome",
        // A page about private windows, in an ordinary window.
        "Navigation privée - Wikipédia - Google Chrome",
        "Navigation privée — Wikipédia — Mozilla Firefox",
        "Приватный просмотр — Википедия — Mozilla Firefox",
        "プライベートブラウジング - Wikipedia - Google Chrome",
        "无痕浏览 - 维基百科 - Google Chrome",
        // Ordinary documents with such a word in them.
        "Umfrage (anonym).odt — LibreOffice Writer",
        "Vie privée.odt — LibreOffice Writer",
        "Umfrage anonym",
        "गुप्त साम्राज्य - Google Chrome",
        "シークレット・ガーデン - Google Chrome",
        "Discours privé",
        "",
    ] {
        assert!(!ns.hides(&window(title)), "{title}");
    }
}

#[test]
fn the_english_words_hide_as_before() {
    let ns = NeverShow::default();
    for title in [
        "Example — Mozilla Firefox Private Browsing",
        "Example - Google Chrome (Incognito)",
        "New Incognito tab - Google Chrome",
        "Example and 1 more page - [InPrivate] - Microsoft Edge",
        "Private notes",
        "my PRIVATE notes.txt",
    ] {
        assert!(ns.hides(&window(title)), "{title}");
    }
}

#[test]
fn accents_written_apart_and_words_joined_to_the_brand_still_hide() {
    let ns = NeverShow::default();
    for title in [
        // "é" as "e" and a combining accent (NFD), as some apps write it.
        "Recettes \u{2014} Navigation prive\u{301}e de Mozilla Firefox",
        "Rece\u{301}pty \u{2014} Duye\u{323}\u{302}t web rie\u{302}ng tu\u{31b}",
        // A Chinese or Japanese tail written straight after the brand.
        "Example \u{2014} Mozilla Firefox\u{9690}\u{79c1}\u{6d4f}\u{89c8}",
        "Example \u{2014} Mozilla Firefox\u{30d7}\u{30e9}\u{30a4}\u{30d9}\u{30fc}\u{30c8}\u{30d6}\u{30e9}\u{30a6}\u{30b8}\u{30f3}\u{30b0}",
    ] {
        assert!(ns.hides(&window(title)), "{title}");
    }
    // A Latin word joined to the words still isn't them.
    assert!(!ns.hides(&window("Example - Unternavigation privée")));
}

#[test]
fn the_first_reviews_titles_hide_as_ruled() {
    let ns = NeverShow::default();
    // One-word bracketed tails fail closed (ruled: leave as is), and Brave's
    // Tor window has the English word.
    for title in [
        "Budget (privat)",
        "Reunión (privada)",
        "Example - Brave (Private with Tor)",
        "Example \u{2014} Mozilla Firefox\u{9690}\u{79c1}\u{6d4f}\u{89c8}",
    ] {
        assert!(ns.hides(&window(title)), "{title}");
    }
}
