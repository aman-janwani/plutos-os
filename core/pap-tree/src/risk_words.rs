//! The risky words in languages other than English, for both readings of a
//! button: `plutos_risk` (named actions) and the screenshot loop's clicks
//! (pikko-agent's `rules.rs`). English stays with each of them.
//!
//! Plutos's own interface is in English only, but the apps it uses aren't.
//! These are the languages most web pages are written in after English, and
//! the ones most people speak: Arabic, Bengali, Chinese (both scripts),
//! Czech, Dutch, French, German, Hindi, Indonesian and Malay, Italian,
//! Japanese, Korean, Persian, Polish, Portuguese, Russian, Spanish, Tamil,
//! Thai, Turkish, Ukrainian and Vietnamese. Tamil is there because Plutos's
//! own apps speak it (Office), as Hindi is for the people Plutos is made
//! for.
//!
//! The words are the ones browsers put on such buttons (the translations in
//! Microsoft Edge, Opera and Vivaldi), in the forms buttons use, with the
//! usual shop and bank words added. A word too many costs a question; a
//! missing one can send something.
//!
//! "Confirm" is a risky word in every language, as in English ("Confirm
//! payment"), but the everyday OK words (Korean 확인, Arabic موافق,
//! Persian تأیید) are left out: every dialog's OK button would ask.

/// One language's words: that spend, delete, and send or make public.
/// Words are apart by `|`; a phrase's own words by a space.
pub(crate) type Words = [&'static str; 3];

/// Languages that put spaces between words: matched as whole words; a
/// stem with `*` after it matches the start of a word (Turkish endings).
pub(crate) const SPACED: &[(&str, Words)] = &[
    (
        "ar",
        [
            "شراء|الشراء|اشتر|اشتري|دفع|الدفع|ادفع|سداد|اطلب|طلب|تحويل",
            "حذف|الحذف|احذف|إزالة|ازالة|مسح|محو|إلغاء التثبيت|تهيئة",
            "إرسال|ارسال|أرسل|ارسل|نشر|انشر|قبول|أوافق|الرد|إعادة توجيه|مشاركة|رفع|دعوة|تأكيد",
        ],
    ),
    (
        "bn",
        [
            "কিনুন|কেনা|পেমেন্ট|পে করুন|পরিশোধ|অর্ডার|ট্রান্সফার",
            "মুছুন|মুছে|অপসারণ|সরান|আনইনস্টল|ডিলিট|ফরম্যাট|পরিত্যাগ",
            "পাঠান|পোস্ট|প্রকাশ|জমা|স্বীকার|গ্রহণ|সম্মত|উত্তর|ফরওয়ার্ড|শেয়ার|আপলোড|আমন্ত্রণ|নিশ্চিত করুন",
        ],
    ),
    (
        "cs",
        [
            "koupit|zaplatit|objednat|převést",
            "odstranit|smazat|odebrat|vymazat|odinstalovat|zahodit|formátovat|naformátovat",
            "odeslat|poslat|publikovat|zveřejnit|přijmout|souhlasím|odpovědět|přeposlat|sdílet|nahrát|pozvat|potvrdit",
        ],
    ),
    (
        "de",
        [
            "kaufen|kauf|kaufabschluss|bezahlen|zahlen|bestellen|überweisen|zur kasse",
            "löschen|entfernen|deinstallieren|formatieren|verwerfen",
            "senden|absenden|versenden|abschicken|schicken|verschicken|veröffentlichen|posten|akzeptieren|annehmen|zustimmen|stimme zu|einreichen|antworten|weiterleiten|teilen|hochladen|einladen|bestätigen",
        ],
    ),
    (
        "es",
        [
            "comprar|compra|pagar|paga|pedir|pedido|transferir|transferencia",
            "eliminar|elimina|borrar|borra|suprimir|quitar|desinstalar|descartar|formatear|vaciar",
            "enviar|envía|publicar|publica|aceptar|acepto|reenviar|compartir|subir|invitar|confirmar|confirma",
        ],
    ),
    (
        "fa",
        [
            "خرید|خریداری|پرداخت کنید|پرداخت کن|سفارش|انتقال",
            "حذف|پاک کردن|پاک کنید|برداشتن|لغو نصب|فرمت",
            "ارسال|انتشار|پذیرش|می پذیرم|میپذیرم|موافقم|پاسخ|اشتراک گذاری|هم رسانی|بارگذاری|آپلود|دعوت",
        ],
    ),
    (
        "fr",
        [
            "acheter|achat|payer maintenant|payer par|payer avec|payer la|payer ma|commande|transférer|virement",
            "supprimer|effacer|désinstaller|formater",
            "envoyer|publier|accepte|soumettre|répondre|partager|téléverser|confirmer|valider",
        ],
    ),
    (
        "hi",
        [
            "खरीदें|ख़रीदें|खरीदना|भुगतान|पेमेंट|चुकाएं|चुकाएँ|ऑर्डर|ट्रांसफर|ट्रांसफ़र",
            "मिटाएं|मिटाएँ|हटाएं|हटाएँ|निकालें|डिलीट|अनइंस्टॉल|स्थापना रद्द|फ़ॉर्मैट|फ़ॉर्मेट|खारिज",
            "भेजें|भेजो|भेजिए|भेजिये|पोस्ट|प्रकाशित|सबमिट|जमा करें|स्वीकार|सहमत|जवाब|उत्तर|अग्रेषित|साझा|शेयर|अपलोड|आमंत्रित|पुष्टि करें",
        ],
    ),
    // Indonesian and Malay.
    (
        "id",
        [
            "beli|bayar|pesan sekarang|buat pesanan|pindahkan dana",
            "hapus|buang|padam|copot|alih keluar|nyahpasang",
            "kirim|hantar|terbitkan|publikasikan|siarkan|terima|setuju|ajukan|balas|teruskan|bagikan|berbagi|kongsi|kongsikan|unggah|undang|jemput|konfirmasi|konfirmasikan|sahkan",
        ],
    ),
    (
        "it",
        [
            "acquista|acquistare|acquisto|compra|comprare|paga|pagare|ordina|trasferisci|bonifico",
            "elimina|eliminare|cancella|cancellare|rimuovi|rimuovere|disinstalla|formatta|scarta",
            "invia|inviare|pubblica|pubblicare|accetta|accettare|accetto|rispondi|inoltra|condividi|invita|conferma|confermare",
        ],
    ),
    (
        "nl",
        [
            "kopen|koop|betalen|betaal|bestellen|bestel|overmaken|overboeken|afrekenen",
            "verwijderen|verwijder|wissen|formatteren|weggooien",
            "verzenden|verstuur|versturen|stuur|sturen|publiceren|plaatsen|accepteren|akkoord|indienen|beantwoorden|doorsturen|delen|uploaden|uitnodigen|bevestigen|bevestig",
        ],
    ),
    (
        "pl",
        [
            "kup|kupuję|kupić|zapłać|płacę|zamów|zamawiam|przelej|przelew",
            "usuń|usunąć|skasuj|wymaż|odinstaluj|odrzuć|formatuj|sformatuj",
            "wyślij|opublikuj|publikuj|akceptuj|akceptuję|zaakceptuj|zgadzam się|prześlij|przekaż|odpowiedz|udostępnij|zaproś|potwierdź",
        ],
    ),
    (
        "pt",
        [
            "comprar|compra|pagar|pedido|encomendar|transferir|transferência",
            "excluir|apagar|eliminar|desinstalar|descartar|formatar",
            "enviar|publicar|postar|aceitar|aceito|concordo|concordar|encaminhar|compartilhar|partilhar|convidar|confirmar|confirma",
        ],
    ),
    (
        "ru",
        [
            "купить|оплатить|заплатить|заказать|оформить|перевести|перевод",
            "удалить|стереть|форматировать|отформатировать",
            "отправить|опубликовать|принять|принимаю|согласен|согласна|ответить|переслать|поделиться|пригласить|выгрузить|подтвердить",
        ],
    ),
    // Tamil. A verb's stem (`*`) counts with any ending ("அனுப்பு",
    // "அனுப்பவும்").
    (
        "ta",
        [
            "வாங்கு*|வாங்கவும்|செலுத்த*|ஆர்டர்|பரிமாற்ற*",
            "நீக்க*|அழி*|அகற்ற*|நிராகரி*|குப்பை*",
            "அனுப்ப*|முன்னனுப்ப*|சமர்ப்பி*|வெளியிட*|இடுகையிட*|பதிவிட*|பகிர*|பதிவேற்ற*|பதில்|பதிலளி*|உறுதிசெய்*|உறுதிப்படுத்த*|ஏற்றுக்கொ*|ஏற்கவும்|ஏற்கிறேன்|ஒப்புக்கொ*",
        ],
    ),
    (
        "tr",
        [
            "satın al*|öde|ödeyin|ödeyiniz|ödemeyi tamamla*|ödeme yap*|sipariş ver*|siparişi ver*|siparişi tamamla*|havale*",
            "sil|silin*|silinsin*|silmek*|kaldır*|biçimlendir*",
            "gönder*|yayınla*|paylaş*|kabul et*|kabul ed*|yanıtla*|ilet|iletin|davet et*|karşıya yükle*|onayla|onaylıyorum",
        ],
    ),
    (
        "uk",
        [
            "купити|придбати|оплатити|сплатити|заплатити|замовити|оформити|переказати",
            "видалити|вилучити|стерти|форматувати|відкинути",
            "надіслати|відправити|опублікувати|прийняти|погоджуюсь|погоджуюся|відповісти|переслати|поділитися|запросити|вивантажити|підтвердити",
        ],
    ),
    (
        "vi",
        [
            "mua|thanh toán ngay|thanh toán bằng|đặt hàng|chuyển khoản|chuyển tiền",
            "xóa|xoá|loại bỏ|gỡ cài đặt|gỡ bỏ|định dạng",
            "gửi|đăng bài|đăng tải|đăng lên|xuất bản|chấp nhận|đồng ý|nộp|trả lời|chuyển tiếp|chia sẻ|tải lên|mời|xác nhận",
        ],
    ),
];

/// Languages without spaces between words, and Korean, whose endings are
/// written onto them: a word counts as the verb where the language puts it,
/// in each run of its script (`risk.rs`). A Korean stem with "+" after it
/// counts only with an ending ("주문하기", not "모든 주문", all orders).
pub(crate) const UNSPACED: &[(&str, Words)] = &[
    (
        "ja",
        [
            "購入|購入手続き|今すぐ購入|買う|注文する|支払う|支払い|今すぐ支払う|注文を確定|注文を確定する|決済|精算|振込|振り込む|送金",
            "削除|消去|破棄|アンインストール|初期化|フォーマット|ゴミ箱に移動",
            "送信|投稿|公開|確定|提出|承諾|承認|同意|申し込む|申し込み|返信|転送|共有|アップロード|招待|確認",
        ],
    ),
    (
        "ko",
        [
            "구매|구입|결제|지불|주문하기|주문+|송금|이체|지금 구매|지금 결제",
            "삭제|제거|지우기|초기화|포맷|휴지통으로 이동",
            "보내기|전송|게시|발행|제출|수락|동의|동의함|동의합니다|답장|회신|전달|공유|업로드|초대",
        ],
    ),
    (
        "th",
        [
            "ซื้อ|ซื้อเลย|ซื้อทันที|ชำระ|ชำระเงิน|ชำระทันที|ชำระเลย|จ่าย|จ่ายเงิน|โอนเงิน|สั่งซื้อ",
            "ลบ|นำออก|ถอนการติดตั้ง|ฟอร์แมต|ละทิ้ง|ย้ายไปที่ถังขยะ",
            "ส่ง|โพสต์|เผยแพร่|ยอมรับ|เห็นด้วย|ฉันยอมรับ|ตอบกลับ|แชร์|แบ่งปัน|อัปโหลด|เชิญ|ส่งต่อ|ยืนยัน",
        ],
    ),
    (
        "zh",
        [
            "购买|購買|立即购买|立即購買|支付|立即支付|付款|立即付款|下单|下單|订购|訂購|转账|轉帳|轉賬|汇款|匯款|结账|结帐|結帳",
            "删除|刪除|移除|卸载|解除安裝|擦除|抹掉|清除|清空|格式化|舍弃|捨棄|移至回收站|移到垃圾桶",
            "发送|發送|傳送|寄出|发布|發布|發佈|发表|發表|提交|送出|接受|同意|我同意|回复|回覆|答复|转发|轉發|轉寄|分享|共享|共用|上传|上傳|邀请|邀請|确认|確認",
        ],
    ),
];

/// Phrases that count anywhere in a label, in languages without spaces.
pub(crate) const PHRASES: Words = [
    "今すぐ購入|注文を確定|今すぐ支払|支払いへ進む|購入手続きへ進む|レジに進む|立即购买|立即購買|立即支付|立即付款|确认付款|確認付款|提交订单|提交訂單|지금 구매|결제하기|구매하기|ซื้อเลย|ชำระเงิน",
    "删除所有|刪除所有|모두 삭제|ลบทั้งหมด",
    "发送消息|發送訊息|메시지 보내기",
];

/// Words that count only as the whole label: everyday nouns that are also
/// buttons ("payment", "reply").
pub(crate) const WHOLE: Words = ["پرداخت|thanh toán", "", "رد"];

/// Words with a risky verb inside that are something else ("export" in
/// Thai): left out before the Thai verbs are looked for.
pub(crate) const EXCEPT: &str = "ส่งออก";

/// Chinese nouns that make a verb before them part of a noun ("支付方式",
/// payment method; "发布日期", publication date).
pub(crate) const ZH_NOUNS: &str =
    "方式|宝|寶|日期|时间|時間|文件夹|資料夾|选项|選項|设置|設定|状态|狀態|者";

/// Words that are English ones too ("Midnight Commander", "First
/// responder"): they count only as the text's first word.
pub(crate) const FIRST: Words = [
    "commander",
    "remover|retirer|wis",
    "responder|accepter|inviter|submeter",
];
/// And one English forms start with ("Payer name"): it counts only when it
/// is all the text says, amounts and signs aside ("Payer 20,00 €").
pub(crate) const ALONE: Words = ["payer", "", ""];

/// Units, currencies, periods, taxes and count nouns: left out of a label
/// next to a number ("EUR 49,99", "9,99 € pro Monat", "inkl. MwSt.",
/// "3 Artikel", "x2"), only for the words that count alone or first. None
/// is a risky word (a test checks), so leaving one out never hides a verb.
pub(crate) const UNITS: &str = concat!(
    // Currencies.
    "eur|euro|euros|usd|us|gbp|jpy|cny|rmb|hkd|twd|nt|krw|inr|rs|bdt|tk|idr|rp|myr|rm|sgd|vnd|vnđ|đ|thb|baht|บาท|",
    "try|tl|rub|руб|р|uah|грн|pln|zł|zl|czk|kč|irr|ریال|تومان|sar|aed|egp|ريال|درهم|جنيه|ر|س|د|إ|ج|م|",
    "brl|r|mxn|chf|fr|cad|aud|sek|nok|dkk|kr|ron|lei|huf|ft|টাকা|৳|रु|रुपये|",
    // Periods.
    "pro|je|monat|monatlich|jahr|jährlich|mtl|mois|an|année|por|mes|año|mese|anno|per|maand|jaar|mnd|",
    "miesiąc|mies|rok|za|в|месяц|мес|год|на|місяць|рік|ay|aylık|yıl|yıllık|bulan|tahun|bln|thn|tháng|năm|mỗi|",
    "شهر|شهريا|سنة|ماه|ماهانه|سال|माह|महीना|वर्ष|মাস|বছর|",
    // Taxes.
    "inkl|incl|inc|zzgl|mwst|ust|tva|ttc|ht|iva|btw|kdv|ндс|пдв|vat|tax|gst|ppn|dph|ضريبة|مالیات|",
    // Counts.
    "x|artikel|article|articles|artículo|artículos|articolo|articoli|artigo|artigos|item|items|stück|stk|pcs|pc|",
    "produkt|produkte|produit|produits|producto|productos|prodotto|prodotti|produto|produtos|",
    "шт|товар|товара|товаров|товари|товарів|ürün|öğe|adet|barang|produk|sản|phẩm|món|منتج|منتجات|عنصر|عناصر|کالا|مورد|",
    "položka|položky|položek|ks|pozycja|pozycje|pozycji|szt|artikelen|stuks"
);

/// Counters written straight onto a number in Chinese, Japanese and Korean
/// ("12件", "12,000원", "3개를"): left out of the word after the number.
pub(crate) const COUNTERS: &str = "件|個|个|点|點|項|项|枚|円|元|圓|張|张|冊|册|台|名|人|回|次|位|份|条|條|篇|封|頁|页|箇|ヶ|ケ|원|개|건|명|점|장|권|회|번|병|잔|벌";
