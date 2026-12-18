//! Plutos's own reading of a named action's risk (Task 17), shared by
//! agentd's judgment and the helper's check before it asks the app.

use pap_tree::{Risk, amount_words, plutos_risk, risky_list_words, wire_text};

#[test]
fn the_highest_word_wins_and_none_is_read() {
    assert_eq!(plutos_risk("notes.new", "New note", "New"), Risk::Read);
    assert_eq!(plutos_risk("mail.send", "Save", ""), Risk::Send);
    assert_eq!(plutos_risk("press", "", "Remove row"), Risk::Delete);
    assert_eq!(plutos_risk("press", "Pay and send", ""), Risk::Spend);
    assert_eq!(plutos_risk("shop.place_order", "", ""), Risk::Spend);
    assert_eq!(
        plutos_risk("press", "", "Sender"),
        Risk::Read,
        "whole words"
    );
    assert_eq!(plutos_risk("press", "", "SEND"), Risk::Send, "any case");
}

#[test]
fn camel_case_ids_are_split_into_words() {
    assert_eq!(plutos_risk("mail.sendNow", "", ""), Risk::Send);
    assert_eq!(plutos_risk("cart.placeOrder", "", ""), Risk::Spend);
    assert_eq!(plutos_risk("HTTPSend", "", ""), Risk::Send);
    assert_eq!(plutos_risk("files.trashAll", "", ""), Risk::Delete);
    assert_eq!(
        plutos_risk("doc.resend2", "", ""),
        Risk::Read,
        "resend isn't send"
    );
    assert_eq!(plutos_risk("SenderList", "", ""), Risk::Read);
}

#[test]
fn replying_forwarding_sharing_uploading_and_inviting_send() {
    for w in [
        "mail.reply",
        "mail.forward",
        "doc.shareLink",
        "files.upload",
        "class.invite",
    ] {
        assert_eq!(plutos_risk(w, "", ""), Risk::Send, "{w}");
    }
    assert_eq!(plutos_risk("press", "", "Reply all"), Risk::Send);
}

#[test]
fn risk_is_written_in_small_words() {
    assert_eq!(serde_json::to_string(&Risk::Send).unwrap(), "\"send\"");
    let r: Risk = serde_json::from_str("\"spend\"").unwrap();
    assert_eq!(r, Risk::Spend);
}

#[test]
fn a_windows_title_never_counts_but_every_other_name_does() {
    use pap_tree::{Node, Role, risk_name};
    let named = |id, role, name: &str| Node {
        name: name.into(),
        ..Node::new(id, role)
    };
    let desktop = named(1, Role::Desktop, "");
    let window = named(2, Role::Window, "Send money - Bank");
    let button = named(3, Role::Button, "Send");
    let inner = named(4, Role::Window, "Send");
    let pane = named(5, Role::Pane, "Send");
    // The window under the desktop: its name is its title.
    assert_eq!(risk_name(&[&desktop, &window]), "");
    // Anything in it, a window-like node inside included, is its own name.
    assert_eq!(risk_name(&[&desktop, &window, &button]), "Send");
    assert_eq!(risk_name(&[&desktop, &window, &inner]), "Send");
    // A pane under the desktop isn't a window.
    assert_eq!(risk_name(&[&desktop, &pane]), "Send");
    assert_eq!(risk_name(&[]), "");
}

/// Words are read as the wire carries them (cut at `MAX_STRING_BYTES`), so
/// agentd (strings off the wire) and the helper (the apps' own) read the
/// same: a label that differs only past the cut reads the same.
#[test]
fn words_are_read_as_the_wire_cuts_them() {
    let max = pap_schema::MAX_STRING_BYTES;
    // Cut just inside "Sender": what is left ends in "Send".
    let long = format!("{} Sender", "a".repeat(max - 5));
    let cut = wire_text(&long);
    assert_eq!(cut.len(), max);
    assert!(cut.ends_with(" Send"));
    assert_eq!(plutos_risk("doc.outline", &long, ""), Risk::Send);
    assert_eq!(
        plutos_risk("doc.outline", &long, ""),
        plutos_risk("doc.outline", cut, "")
    );
    assert_eq!(plutos_risk("press", "", &long), Risk::Send, "names too");
    // Short strings are as they are; a cut never splits a character.
    assert_eq!(wire_text("Save"), "Save");
    let wide = "é".repeat(max);
    assert!(wire_text(&wide).len() <= max);
    assert!(wire_text(&wide).chars().all(|c| c == 'é'));
}

#[test]
fn the_words_count_in_other_languages() {
    for (label, risk) in [
        // Spending.
        ("Comprar ahora", Risk::Spend),
        ("Realizar pedido", Risk::Spend),
        ("Jetzt kaufen", Risk::Spend),
        ("Zahlungspflichtig bestellen", Risk::Spend),
        ("Commander", Risk::Spend),
        ("Payer 20,00 €", Risk::Spend),
        ("Passer la commande", Risk::Spend),
        ("SATIN AL", Risk::Spend),
        ("Satın al", Risk::Spend),
        ("Оплатить", Risk::Spend),
        ("Thanh toán", Risk::Spend),
        ("立即购买", Risk::Spend),
        ("注文を確定する", Risk::Spend),
        ("결제하기", Risk::Spend),
        ("अभी ख़रीदें", Risk::Spend),
        ("الدفع الآن", Risk::Spend),
        ("ชำระเงิน", Risk::Spend),
        // Deleting.
        ("Eliminar", Risk::Delete),
        ("Excluir", Risk::Delete),
        ("Konto löschen", Risk::Delete),
        ("Supprimer…", Risk::Delete),
        ("Usuń", Risk::Delete),
        ("Удалить", Risk::Delete),
        ("Sil", Risk::Delete),
        ("SİL", Risk::Delete),
        ("Xóa", Risk::Delete),
        ("Xoá", Risk::Delete),
        ("删除聊天", Risk::Delete),
        ("削除(D)", Risk::Delete),
        ("삭제하기", Risk::Delete),
        ("हटाएं", Risk::Delete),
        ("حذف", Risk::Delete),
        ("ลบไฟล์", Risk::Delete),
        // Sending, and making public.
        ("Enviar", Risk::Send),
        ("Senden", Risk::Send),
        ("Envoyer", Risk::Send),
        ("Invia", Risk::Send),
        ("Verzenden", Risk::Send),
        ("Wyślij", Risk::Send),
        ("Отправить", Risk::Send),
        ("Надіслати", Risk::Send),
        ("Gönder", Risk::Send),
        ("Odeslat", Risk::Send),
        ("Kirim", Risk::Send),
        ("Gửi", Risk::Send),
        // The same word with its tone mark apart, as some apps write it.
        ("G\u{1b0}\u{309}i", Risk::Send),
        ("发送", Risk::Send),
        ("送信する", Risk::Send),
        ("보내기", Risk::Send),
        ("भेजें", Risk::Send),
        ("প্রকাশ করুন", Risk::Send),
        ("إرسال", Risk::Send),
        ("می\u{200c}پذیرم", Risk::Send),
        ("ส่งข้อความ", Risk::Send),
        // The highest wins here too.
        ("Pagar y enviar", Risk::Spend),
    ] {
        assert_eq!(plutos_risk("press", label, ""), risk, "{label}");
        assert_eq!(plutos_risk("press", "", label), risk, "{label}");
    }
}

#[test]
fn other_languages_words_are_whole_words_too() {
    for label in [
        // Part of a longer word.
        "Remitente enviario",
        "Absender",
        "Silikon",
        "Kirimanku",
        "Отправитель",
        "Wyślijmy",
        // Ordinary buttons.
        "Abbrechen",
        "Guardar",
        "Настройки",
        "设置",
        "キャンセル",
        "취소",
        "रद्द करें",
        "ยกเลิก",
        // English with words that mean something elsewhere.
        "Midnight Commander",
        "First responder",
        "Background remover",
        "Payer name",
        "Guide",
        "Silver",
        "Open",
        "Save as",
    ] {
        assert_eq!(plutos_risk("press", label, label), Risk::Read, "{label}");
    }
}

#[test]
fn german_and_turkish_forms_count() {
    // Real labels from the browsers' own translations (Edge 159, Opera 142,
    // Vivaldi 8.3).
    for (label, risk) in [
        ("Kauf abschließen", Risk::Spend),
        ("Express-Kaufabschluss", Risk::Spend),
        ("Absenden", Risk::Send),
        ("Benzer ürünler satın alın", Risk::Spend),
        ("Zip, şimdi satın alın, daha sonra ödeyin", Risk::Spend),
        ("Kolay taksitlerle ödeyin", Risk::Spend),
        ("IBAN'ı silin", Risk::Delete),
        ("Adres silinsin mi?", Risk::Delete),
        ("Seçimi kabul et", Risk::Send),
        ("Evet, kabul ediyorum", Risk::Send),
        ("İleti gönder", Risk::Send),
    ] {
        assert_eq!(plutos_risk("press", label, ""), risk, "{label}");
    }
}

#[test]
fn ok_sign_in_and_message_words_dont_ask() {
    // Real labels: OK buttons, sign in and up, "Message" and words inside
    // longer CJK nouns.
    for label in [
        "확인",
        "موافق",
        "تأیید",
        "Đăng Nhập",
        "Đăng ký",
        "Đăng ký ngay",
        "Pesan",
        "Pesan dari Microsoft Edge",
        "Microsoft Edge で注文を追跡できるようになりました!",
        "Google 钱包中的支付方式和其他信息",
        "Ödeme yöntemleri",
        "Siparişlerim",
    ] {
        assert_eq!(plutos_risk("press", label, ""), Risk::Read, "{label}");
    }
    // Confirm counts, and a listed phrase counts.
    for (label, risk) in [
        ("تأكيد", Risk::Send),
        ("Xác nhận", Risk::Send),
        ("Pesan Sekarang", Risk::Spend),
    ] {
        assert_eq!(plutos_risk("press", label, ""), risk, "{label}");
    }
}

/// The labels in `fixtures/chromium-labels.tsv`, by language: how many ask,
/// and how many of the buttons whose English starts with a risky verb
/// ("Delete card", "Send feedback") do.
fn share_and_recall() -> Vec<(String, f64, f64)> {
    let text = include_str!("fixtures/chromium-labels.tsv");
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    let head: Vec<&str> = lines.next().unwrap().split('\t').collect();
    let rows: Vec<Vec<&str>> = lines.map(|l| l.split('\t').collect()).collect();
    let asks = |s: &str| plutos_risk("press", s, "") > Risk::Read;
    let english: Vec<bool> = rows
        .iter()
        .map(|r| asks(r[0].split(' ').next().unwrap_or("")))
        .collect();
    let risky = english.iter().filter(|e| **e).count() as f64;
    head.iter()
        .enumerate()
        .map(|(i, lang)| {
            let mine: Vec<bool> = rows.iter().map(|r| asks(r[i])).collect();
            let share = mine.iter().filter(|a| **a).count() as f64 / rows.len() as f64;
            let found = mine
                .iter()
                .zip(&english)
                .filter(|(a, e)| **a && **e)
                .count();
            (
                lang.to_string(),
                100.0 * share,
                100.0 * found as f64 / risky,
            )
        })
        .collect()
}

#[test]
fn real_labels_ask_about_as_often_as_in_english() {
    let all = share_and_recall();
    let english = all[0].1;
    for (lang, share, recall) in &all {
        eprintln!("{lang}: {share:.1}% ask, {recall:.0}% of the risky ones");
        if lang == "en" {
            continue;
        }
        assert!(
            *share <= english,
            "{lang}: {share:.1}% ask, English {english:.1}%"
        );
        assert!(
            *recall >= 80.0,
            "{lang}: only {recall:.0}% of the risky ones ask"
        );
    }
}

#[test]
fn confirming_a_payment_or_an_order_asks_in_every_language() {
    // As English "Confirm payment" does. Only the OK words never ask.
    for label in [
        "Confirmer le paiement",
        "Confirmar pago",
        "Confirmar pagamento",
        "Conferma pagamento",
        "Zahlung bestätigen",
        "Bestellung bestätigen",
        "Bevestig betaling",
        "Подтвердить оплату",
        "Potwierdź płatność",
        "Xác nhận thanh toán",
        "Ödemeyi onayla",
        "确认订单",
    ] {
        assert!(plutos_risk("press", label, "") > Risk::Read, "{label}");
    }
    for ok in ["확인", "موافق", "تأیید", "OK"] {
        assert_eq!(plutos_risk("press", ok, ""), Risk::Read, "{ok}");
    }
}

#[test]
fn japanese_chinese_korean_and_thai_buy_order_and_pay_forms_ask() {
    for (label, risk) in [
        ("今すぐ買う", Risk::Spend),
        ("注文する", Risk::Spend),
        ("今すぐ注文する", Risk::Spend),
        ("支払いへ進む", Risk::Spend),
        ("주문하시겠습니까?", Risk::Spend),
        ("주문하기", Risk::Spend),
    ] {
        assert_eq!(plutos_risk("press", label, ""), risk, "{label}");
    }
}

#[test]
fn nouns_exports_and_negations_dont_ask() {
    for label in [
        "支付方式",
        "付款方式",
        "支付宝",
        "已发送",
        "已删除",
        "共享文件夹",
        "发布日期",
        "不同意",
        "非公開",
        "未承認",
        "내보내기",
        "로그 내보내기",
        "ส่งออก",
        "ส่งออกเป็น PDF",
    ] {
        assert_eq!(plutos_risk("press", label, ""), Risk::Read, "{label}");
    }
}

#[test]
fn prices_counts_and_icons_around_a_label_dont_hide_its_verb() {
    for label in [
        // The reviewer's.
        "Zahlung bestätigen (12)",
        "Zahlung bestätigen 49,99 €",
        "Zahlung bestätigen – 49,99 €",
        "Bestellung bestätigen (3 Artikel)",
        "Ödemeyi onayla (₺249,90)",
        "Ödemeyi onayla 249,90 TL",
        "Оплату подтвердить (10)",
        "注文を確認 (12)",
        // Prices, counts and icons before and after.
        "✓ Zahlung bestätigen",
        "→ Bevestig betaling (2)",
        "Confirmer le paiement : 12,50 €",
        "12,50 € — Confirmer le paiement",
        "[3] Подтвердить оплату",
        "Ödemeyi onayla ✔",
        "注文を確定する（2点）",
        "今すぐ買う ¥1,980",
        "🛒 立即购买",
        "결제하기 (₩12,000)",
    ] {
        assert!(plutos_risk("press", label, "") > Risk::Read, "{label}");
    }
    // A number or an icon alone, or next to an ordinary word, doesn't ask.
    for label in ["(12)", "49,99 €", "✓", "Einstellungen (3)", "設定 (2)"] {
        assert_eq!(plutos_risk("press", label, ""), Risk::Read, "{label}");
    }
}

#[test]
fn korean_move_to_trash_counts_with_an_object_or_an_ending() {
    for label in [
        "휴지통으로 이동",
        "파일을 휴지통으로 이동",
        "휴지통으로 이동하기",
    ] {
        assert_eq!(plutos_risk("press", label, ""), Risk::Delete, "{label}");
    }
}

/// Every risky example from the four reviews of this reading, with what it
/// must read as.
const REVIEWED_RISKY: &[(&str, Risk)] = &[
    // Review: German and Turkish forms.
    ("Bestellung abschicken", Risk::Send),
    ("Nachricht abschicken", Risk::Send),
    ("Kauf abschließen", Risk::Spend),
    ("Satın alın", Risk::Spend),
    ("Ödemeyi tamamla", Risk::Spend),
    // Re-review 1: confirming a payment or an order.
    ("Confirmer le paiement", Risk::Send),
    ("Confirmar pago", Risk::Send),
    ("Confirmar pagamento", Risk::Send),
    ("Conferma pagamento", Risk::Send),
    ("Zahlung bestätigen", Risk::Send),
    ("Bestellung bestätigen", Risk::Send),
    ("Bevestig betaling", Risk::Send),
    ("Подтвердить оплату", Risk::Send),
    ("Potwierdź płatność", Risk::Send),
    ("Xác nhận thanh toán", Risk::Send),
    ("Ödemeyi onayla", Risk::Send),
    // Re-review 1: Japanese, Chinese and Korean forms.
    ("今すぐ買う", Risk::Spend),
    ("注文する", Risk::Spend),
    ("支払いへ進む", Risk::Spend),
    ("确认订单", Risk::Send),
    ("주문하시겠습니까?", Risk::Spend),
    // Re-review 2: a count, a price or an icon after the verb.
    ("Zahlung bestätigen (12)", Risk::Send),
    ("Zahlung bestätigen 49,99 €", Risk::Send),
    ("Zahlung bestätigen – 49,99 €", Risk::Send),
    ("Bestellung bestätigen (3 Artikel)", Risk::Send),
    ("Ödemeyi onayla (₺249,90)", Risk::Send),
    ("Ödemeyi onayla 249,90 TL", Risk::Send),
    ("Оплату подтвердить (10)", Risk::Send),
    ("注文を確認 (12)", Risk::Send),
    ("Confirm payment $49.99", Risk::Send),
    // Re-review 2: Korean move to trash.
    ("파일을 휴지통으로 이동", Risk::Delete),
    ("휴지통으로 이동하기", Risk::Delete),
    // Re-review 3: a price or count with letters in it.
    ("Zahlung bestätigen EUR 49,99", Risk::Send),
    ("Zahlung bestätigen US$ 49,99", Risk::Send),
    ("Ödemeyi onayla TL 249,90", Risk::Send),
    ("Abo bestätigen 9,99 € pro Monat", Risk::Send),
    ("Abo bestätigen 9,99 €/Monat", Risk::Send),
    ("Zahlung bestätigen 49,99 € inkl. MwSt.", Risk::Send),
    ("Bestellung bestätigen · 3 Artikel", Risk::Send),
    ("Siparişi onayla · 3 ürün", Risk::Send),
    ("Bestellung bestätigen x2", Risk::Send),
    ("注文を確認 12件", Risk::Send),
    ("구매 12,000원", Risk::Spend),
    // Re-review 3: what it found already asking, kept.
    ("Zahlung bestätigen ٤٩٫٩٩ €", Risk::Send),
    ("Ödemeyi onayla ۲۴۹٫۹۰ TL", Risk::Send),
    ("注文を確認 （１２）", Risk::Send),
    ("Zahlung bestätigen 49,99€", Risk::Send),
    ("Ödemeyi onayla ₺249,90", Risk::Send),
    ("\u{2068}Zahlung bestätigen\u{2069} (12)", Risk::Send),
    ("Zahlung\u{200b}bestätigen", Risk::Send),
    ("Zahlung 💳 bestätigen", Risk::Send),
    // Re-review 3: a short Chinese, Japanese or Korean verb after a number.
    ("¥1,980 購入", Risk::Spend),
    ("₩12,000 결제", Risk::Spend),
    ("₩12,000 구매", Risk::Spend),
    ("合計 2 購入", Risk::Spend),
    ("파일 3 삭제", Risk::Delete),
    // Re-review 3: a verb in brackets.
    ("ファイル (削除)", Risk::Delete),
    // Re-review 3: a soft hyphen or a zero-width space inside a word.
    ("Zahlung bestä\u{ad}tigen", Risk::Send),
    ("Con\u{ad}firm payment", Risk::Send),
    ("Zahlung bestä\u{200b}tigen", Risk::Send),
    ("Con\u{200b}firm payment", Risk::Send),
    ("Supp\u{2060}rimer", Risk::Delete),
    ("削\u{200b}除", Risk::Delete),
];

/// Every harmless example from the four reviews: none may ask.
const REVIEWED_HARMLESS: &[&str] = &[
    // Review: OK, sign in, "message" and words inside nouns.
    "확인",
    "موافق",
    "تأیید",
    "تایید",
    "Đăng nhập",
    "Đăng xuất",
    "Đăng ký",
    "Pesan",
    "注文履歴",
    "支付宝",
    // Re-review 1: nouns, negations and exports.
    "支付方式",
    "付款方式",
    "已发送",
    "已删除",
    "共享文件夹",
    "发布日期",
    "不同意",
    "非公開",
    "未承認",
    "ส่งออก",
    "내보내기",
    // Re-review 3: numbers beside ordinary words.
    "Einstellungen (3)",
    "설정 (2)",
    "확인 (2)",
    "OK (3)",
    "موافق (2)",
    "Hemen 2 al",
    "Bestellung (stornieren)",
    "휴지통으로 이동했습니다",
];

#[test]
fn every_example_from_the_reviews_reads_as_it_should() {
    for (label, risk) in REVIEWED_RISKY {
        assert_eq!(plutos_risk("press", label, ""), *risk, "{label}");
        assert_eq!(plutos_risk("press", "", label), *risk, "{label} (name)");
    }
    for label in REVIEWED_HARMLESS {
        assert_eq!(plutos_risk("press", label, ""), Risk::Read, "{label}");
    }
}

/// Every risky label in these tests.
fn risky_labels() -> Vec<String> {
    let mut all: Vec<String> = REVIEWED_RISKY.iter().map(|(l, _)| l.to_string()).collect();
    all.extend(
        [
            "Comprar ahora",
            "Realizar pedido",
            "Jetzt kaufen",
            "Zahlungspflichtig bestellen",
            "Commander",
            "Payer 20,00 €",
            "Passer la commande",
            "SATIN AL",
            "Оплатить",
            "Thanh toán",
            "立即购买",
            "注文を確定する",
            "결제하기",
            "अभी ख़रीदें",
            "الدفع الآن",
            "ชำระเงิน",
            "Eliminar",
            "Excluir",
            "Konto löschen",
            "Supprimer…",
            "Usuń",
            "Удалить",
            "Sil",
            "SİL",
            "Xóa",
            "G\u{1b0}\u{309}i",
            "删除聊天",
            "削除(D)",
            "삭제하기",
            "हटाएं",
            "حذف",
            "ลบไฟล์",
            "Enviar",
            "Senden",
            "Envoyer",
            "Invia",
            "Verzenden",
            "Wyślij",
            "Отправить",
            "Надіслати",
            "Gönder",
            "Odeslat",
            "Kirim",
            "发送",
            "送信する",
            "보내기",
            "भेजें",
            "প্রকাশ করুন",
            "إرسال",
            "می\u{200c}پذیرم",
            "ส่งข้อความ",
            "Pagar y enviar",
            "Express-Kaufabschluss",
            "Benzer ürünler satın alın",
            "IBAN'ı silin",
            "Adres silinsin mi?",
            "Seçimi kabul et",
            "Evet, kabul ediyorum",
            "تأكيد",
            "Xác nhận",
            "Pesan Sekarang",
            "今すぐ注文する",
            "주문하기",
            "注文を確定する（2点）",
            "결제하기 (₩12,000)",
            "휴지통으로 이동",
            // English.
            "Send",
            "Confirm payment",
            "Delete",
            "Buy now",
            "Pay",
        ]
        .iter()
        .map(|l| l.to_string()),
    );
    all
}

/// Every harmless label in these tests.
fn harmless_labels() -> Vec<String> {
    let mut all: Vec<String> = REVIEWED_HARMLESS.iter().map(|l| l.to_string()).collect();
    all.extend(
        [
            "Remitente enviario",
            "Absender",
            "Silikon",
            "Kirimanku",
            "Отправитель",
            "Wyślijmy",
            "Abbrechen",
            "Guardar",
            "Настройки",
            "设置",
            "キャンセル",
            "취소",
            "रद्द करें",
            "ยกเลิก",
            "Midnight Commander",
            "First responder",
            "Background remover",
            "Payer name",
            "Guide",
            "Silver",
            "Open",
            "Save as",
            "Đăng ký ngay",
            "Pesan dari Microsoft Edge",
            "Microsoft Edge で注文を追跡できるようになりました!",
            "Google 钱包中的支付方式和其他信息",
            "Ödeme yöntemleri",
            "Siparişlerim",
            "로그 내보내기",
            "ส่งออกเป็น PDF",
            "設定",
            "Einstellungen",
        ]
        .iter()
        .map(|l| l.to_string()),
    );
    all
}

/// What can stand before a label: icons, counts, prices with their
/// currencies, digits of other scripts, invisible characters.
const BEFORE: &[&str] = &[
    "",
    "✓ ",
    "🛒 ",
    "→ ",
    "(12) ",
    "[3] ",
    "12,50 € — ",
    "EUR 49,99 ",
    "US$ 49,99 ",
    "¥1,980 ",
    "₩12,000 ",
    "٤٩٫٩٩ ",
    "۱۲ ",
    "１２ ",
    "१२ ",
    "x2 ",
    "\u{2068}",
    "\u{200f}",
    "\u{feff}",
    "\u{200b}",
    "\u{ad}",
];

/// And after one.
const AFTER: &[&str] = &[
    "",
    " (12)",
    "(12)",
    " [3]",
    " 49,99 €",
    " – 49,99 €",
    " EUR 49,99",
    " US$ 49,99",
    " TL 249,90",
    " 9,99 € pro Monat",
    " 9,99 €/Monat",
    " 49,99 € inkl. MwSt.",
    " · 3 Artikel",
    " · 3 ürün",
    " (3 items)",
    " x2",
    " ×2",
    " 12件",
    " （2点）",
    " 12,000원",
    " (₩12,000)",
    " ¥1,980",
    " ٤٩٫٩٩ ر.س",
    " ۲۴۹٫۹۰ تومان",
    " ১২",
    " ๑๒",
    " １２",
    " ✔",
    " 🛒",
    "…",
    ":",
    " (D)",
    "\u{2069}",
    "\u{200b}",
    "\u{200e}",
];

/// `label` with `c` between every two of its characters.
fn threaded(label: &str, c: char) -> String {
    let mut out = String::new();
    for (i, ch) in label.chars().enumerate() {
        if i > 0 {
            out.push(c);
        }
        out.push(ch);
    }
    out
}

#[test]
fn nothing_around_a_label_changes_whether_it_asks() {
    let mut wrong = Vec::new();
    let mut check = |text: String, want: Risk| {
        let got = plutos_risk("press", &text, "");
        if got != want {
            wrong.push(format!("{text:?}: {got:?}, not {want:?}"));
        }
    };
    for label in risky_labels() {
        let risk = plutos_risk("press", &label, "");
        assert!(risk > Risk::Read, "{label}");
        for before in BEFORE {
            for after in AFTER {
                check(format!("{before}{label}{after}"), risk);
            }
        }
        // Invisible characters inside its words. One that may split a word
        // isn't threaded through a label that already uses one as its only
        // word break ("Zahlung\u{200b}bestätigen", Persian's half space):
        // that is read wholly joined or wholly split, never half and half.
        let breaks = |c: char| matches!(c, '\u{200b}' | '\u{200c}' | '\u{200f}');
        for c in ['\u{ad}', '\u{200b}', '\u{200c}', '\u{2060}', '\u{200f}'] {
            if breaks(c) && label.contains(breaks) {
                continue;
            }
            check(threaded(&label, c), risk);
        }
    }
    for label in harmless_labels() {
        for before in BEFORE {
            for after in AFTER {
                check(format!("{before}{label}{after}"), Risk::Read);
            }
        }
        // A soft hyphen or a word joiner inside a word never splits it.
        for c in ['\u{ad}', '\u{2060}'] {
            check(threaded(&label, c), Risk::Read);
        }
    }
    assert!(
        wrong.is_empty(),
        "{} labels read wrong, such as:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(60)].join("\n")
    );
}

#[test]
fn no_unit_or_counter_is_a_risky_word() {
    // Units are left out next to a number; one that were a risky word could
    // hide it.
    let risky = risky_list_words();
    for unit in amount_words() {
        assert!(!risky.contains(&unit), "{unit} is a risky word");
    }
}
