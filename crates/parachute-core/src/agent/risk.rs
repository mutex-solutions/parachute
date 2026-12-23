// SPDX-License-Identifier: Apache-2.0 AND MIT
// TERMINAL_APPS and TERMINAL_HINTS extend the lists in agent-sh/computer-use-linux 7767c18,
// src/terminal.rs, Copyright (c) 2026 Avi Fenesh, MIT. See NOTICE at the repository root.

//! What the policy looks for: words on buttons, keys that press or run something, terminal
//! windows. Also [`printable`], which makes text from a model or a screen safe to show in a
//! question. The decisions themselves are in [`super::policy`].
use crate::{Node, Ui};
use std::collections::BTreeSet;

/// Words and phrases on a button that spends, sends, deletes or changes the system. Matched as
/// whole words. Every language is always on: a page need not be in the language of the system.
const RISKY: &[&str] = &[
    // English
    "delete",
    "remove",
    "erase",
    "format",
    "uninstall",
    "install",
    "send",
    "submit",
    "reply",
    "reply all",
    "post",
    "repost",
    "tweet",
    "publish",
    "pay",
    "buy",
    "sell",
    "order",
    "purchase",
    "checkout",
    "check out",
    "book now",
    "reserve",
    "donate",
    "commit to buy",
    "bid",
    "transfer",
    "withdraw",
    "confirm",
    "subscribe",
    "unsubscribe",
    "allow",
    "grant",
    "call",
    "to trash",
    "to the trash",
    "to bin",
    "to the bin",
    "empty trash",
    "empty bin",
    "factory reset",
    "sign out",
    "log out",
    "discard",
    // Vietnamese
    "xóa",
    "xoá",
    "gỡ cài đặt",
    "gửi",
    "trả lời",
    "đăng bài",
    "đăng ký",
    "đăng xuất",
    "mua",
    "đặt hàng",
    "đặt mua",
    "thanh toán",
    "chuyển khoản",
    "chuyển tiền",
    "gọi",
    "xác nhận",
    "cho phép",
    // German
    "löschen",
    "entfernen",
    "deinstallieren",
    "installieren",
    "senden",
    "absenden",
    "abschicken",
    "antworten",
    "veröffentlichen",
    "kaufen",
    "bestellen",
    "bezahlen",
    "überweisen",
    "spenden",
    "abonnieren",
    "kündigen",
    "bestätigen",
    "zulassen",
    "anrufen",
    "abmelden",
    // Spanish and Portuguese
    "eliminar",
    "borrar",
    "excluir",
    "apagar",
    "remover",
    "desinstalar",
    "instalar",
    "enviar",
    "responder",
    "publicar",
    "comprar",
    "compra",
    "pagar",
    "pedido",
    "transferir",
    "donar",
    "doar",
    "suscribirse",
    "confirmar",
    "permitir",
    "llamar",
    "ligar",
    // French
    "supprimer",
    "effacer",
    "désinstaller",
    "installer",
    "envoyer",
    "répondre",
    "publier",
    "acheter",
    "payer",
    "commander",
    "passer la commande",
    "virement",
    "s'abonner",
    "confirmer",
    "autoriser",
    "appeler",
    // Italian
    "elimina",
    "cancella",
    "rimuovi",
    "disinstalla",
    "installa",
    "invia",
    "rispondi",
    "pubblica",
    "acquista",
    "paga",
    "ordina",
    "conferma",
    "consenti",
    "chiama",
    // Dutch
    "verwijderen",
    "verzenden",
    "versturen",
    "beantwoorden",
    "plaatsen",
    "kopen",
    "betalen",
    "bevestigen",
    "toestaan",
    "bellen",
    // Polish
    "usuń",
    "wyślij",
    "odpowiedz",
    "opublikuj",
    "kup",
    "zapłać",
    "zamów",
    "zamawiam",
    "zainstaluj",
    "odinstaluj",
    "potwierdź",
    "zadzwoń",
    // Turkish
    "sil",
    "gönder",
    "yanıtla",
    "satın al",
    "öde",
    "onayla",
    // Russian and Ukrainian
    "удалить",
    "отправить",
    "ответить",
    "опубликовать",
    "купить",
    "оплатить",
    "заказать",
    "оформить заказ",
    "перевести",
    "установить",
    "подтвердить",
    "разрешить",
    "позвонить",
    "видалити",
    "надіслати",
    "купити",
    "оплатити",
    "замовити",
    // Arabic and Hindi
    "حذف",
    "إرسال",
    "شراء",
    "دفع",
    "हटाएं",
    "मिटाएं",
    "भेजें",
    "खरीदें",
];

/// The same for scripts written without spaces (or, for Korean, with endings on the word):
/// matched anywhere in the label.
const RISKY_ANYWHERE: &[&str] = &[
    // Japanese
    "削除",
    "送信",
    "返信",
    "投稿",
    "購入",
    "注文",
    "支払",
    "振込",
    "アンインストール",
    // Chinese
    "删除",
    "刪除",
    "发送",
    "發送",
    "傳送",
    "发布",
    "發佈",
    "回复",
    "回覆",
    "购买",
    "購買",
    "支付",
    "付款",
    "下单",
    "提交",
    "转账",
    "轉帳",
    "卸载",
    // Korean
    "삭제",
    "보내기",
    "전송",
    "답장",
    "구매",
    "결제",
    "주문",
    "송금",
    // Thai
    "ลบ",
    "ส่ง",
    "ซื้อ",
    "ชำระเงิน",
];

/// Risky only as the whole label: "Đăng" posts, "Đăng nhập" signs in.
const RISKY_ALONE: &[&str] = &["đăng"];

/// Labels that hold a risky word but only show something.
const HARMLESS_LABELS: &[&str] = &[
    "order history",
    "order details",
    "order status",
    "view order",
    "view order details",
    "track order",
    "sort order",
];

/// Words on a button that spends or moves money. A spoken yes is not enough for these: see
/// [`is_payment`].
const PAYMENT: &[&str] = &[
    "pay",
    "buy",
    "sell",
    "order",
    "purchase",
    "checkout",
    "check out",
    "book now",
    "reserve",
    "donate",
    "commit to buy",
    "bid",
    "transfer",
    "withdraw",
    "send money",
    "transfers",
    "payments",
    "top up",
    "mua",
    "đặt hàng",
    "đặt mua",
    "thanh toán",
    "chuyển khoản",
    "chuyển tiền",
    "kaufen",
    "bestellen",
    "bezahlen",
    "überweisen",
    "spenden",
    "comprar",
    "compra",
    "pagar",
    "pedido",
    "transferir",
    "donar",
    "doar",
    "acheter",
    "payer",
    "commander",
    "passer la commande",
    "virement",
    "acquista",
    "paga",
    "ordina",
    "kopen",
    "betalen",
    "kup",
    "zapłać",
    "zamów",
    "zamawiam",
    "satın al",
    "öde",
    "купить",
    "оплатить",
    "заказать",
    "оформить заказ",
    "перевести",
    "купити",
    "оплатити",
    "замовити",
    // An order that is confirmed or handed in: "Confirmer la commande", "Conferma ordine".
    "commande",
    "bestellung",
    "bestelling",
    "ordine",
    "sipariş",
    "siparişi",
    "заказ",
    "замовлення",
    "zamówienie",
    "encomenda",
    "đơn hàng",
    "شراء",
    "دفع",
    "खरीदें",
];
/// The same for scripts written without spaces.
const PAYMENT_ANYWHERE: &[&str] = &[
    "購入",
    "注文",
    "支払",
    "振込",
    "购买",
    "購買",
    "支付",
    "付款",
    "下单",
    "订单",
    "訂單",
    "转账",
    "轉帳",
    "구매",
    "결제",
    "주문",
    "송금",
    "ซื้อ",
    "ชำระเงิน",
];
/// Parts of the names of apps and sites where any risky press can move money.
const MONEY_APPS: &[&str] = &[
    "bank",
    "banking",
    "paypal",
    "venmo",
    "revolut",
    "wallet",
    "cashapp",
    "zelle",
    "paisa",
    "momo",
    "zalopay",
    "alipay",
    "coinbase",
    "binance",
    "transferwise",
    "stripe",
    "squareup",
    "vnpay",
    "shopeepay",
    "gpay",
    "monzo",
    "robinhood",
    "metamask",
    "klarna",
    "skrill",
    "payoneer",
    "adyen",
    "braintree",
    "razorpay",
    "hsbc",
    "barclays",
    "santander",
    "monobank",
    "wellsfargo",
    "capitalone",
    "bnpparibas",
    "wells fargo",
    "bbva",
    "natwest",
    "lloyds",
    "sparkasse",
    "vietcombank",
];
/// Banks whose names are short or everyday words: see [`names_bank`].
const BANKS: &[&str] = &[
    "chase",
    "wise",
    "citi",
    "ing",
    "n26",
    "bnp paribas",
    "wells fargo",
    "capital one",
    "schwab",
    "fidelity",
    "truist",
    "techcombank",
];
/// Command-line programs that move money, with [`PAYS`] as one of their words.
const MONEY_PROGRAMS: &[&str] = &[
    "bitcoin-cli",
    "litecoin-cli",
    "electrum",
    "lncli",
    "lightning-cli",
    "monero-wallet-cli",
    "solana",
    "spl-token",
    "cast",
    "stripe",
];
const PAYS: &[&str] = &["send", "pay", "transfer", "withdraw", "charge", "payout"];

/// Window titles of a payment page.
const CHECKOUT_TITLES: &[&str] = &[
    "checkout",
    "payment",
    "place order",
    "thanh toán",
    "kasse",
    "paiement",
    "pago",
    "pagamento",
    "оплата",
];
/// Window titles of a message being written.
const COMPOSE_TITLES: &[&str] = &["compose", "new message", "new email", "write:"];
/// First words of buttons that are safe to press on a payment page.
const CHECKOUT_HARMLESS: &[&str] = &[
    "cancel", "back", "close", "edit", "change", "help", "menu", "search", "show", "hide", "details",
    "reload", "forward", "minimize", "maximize", "restore", "home", "new tab", "bookmark",
];

/// Lower case, one space between words, no invisible characters: a label cannot dodge the word
/// lists by holding a line break, a no-break space, a soft hyphen or a zero-width space.
fn fold(label: &str) -> String {
    let seen: String = label
        .chars()
        .filter(|c| !matches!(c, '\u{200c}' | '\u{200d}') && !is_invisible(*c))
        .collect();
    seen.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Format characters that hide text or change its direction. The two joiners are left out: emoji,
/// Persian and Hindi need them.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
        | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// `text` with control and invisible characters written out (`\u{1b}`, `\n`). A question to the
/// user may hold text from a model or a web page; raw, an escape code could erase the question
/// in a terminal and draw another one. Applying it twice changes nothing.
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || is_invisible(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// [`printable`] for text of several lines: line breaks stay.
pub fn printable_lines(text: &str) -> String {
    text.split('\n').map(printable).collect::<Vec<_>>().join("\n")
}

fn contains_word(hay: &str, word: &str) -> bool {
    hay.match_indices(word).any(|(i, _)| {
        let before = hay[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = hay[i + word.len()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        before && after
    })
}

fn has_any(hay: &str, words: &[&str]) -> bool {
    words.iter().any(|w| contains_word(hay, w))
}

/// Whether pressing `node` needs the user's yes.
pub fn risky_node(ui: &Ui, node: &Node) -> bool {
    let label = fold(&format!("{} {}", node.name, node.value));
    if has_any(&label, RISKY)
        || RISKY_ANYWHERE.iter().any(|w| label.contains(w))
        || RISKY_ALONE.contains(&label.as_str())
    {
        return !HARMLESS_LABELS.contains(&label.as_str());
    }
    if !matches!(node.role.as_str(), "button" | "toggle") {
        return false;
    }
    // "Trash" is a folder in a side bar, but as a button it deletes.
    if has_any(&label, &["trash", "bin"]) {
        return true;
    }
    // On these screens a button the lists do not know may be the one that pays or sends.
    let title = fold(ui.window.as_deref().unwrap_or(""));
    if has_any(&title, CHECKOUT_TITLES) {
        return !CHECKOUT_HARMLESS
            .iter()
            .any(|w| label.starts_with(w) && contains_word(&label, w));
    }
    label.is_empty() && has_any(&title, COMPOSE_TITLES)
}

/// Programs whose window title names a document, and not what the window is for.
const DOCUMENT_APPS: &[&str] = &[
    "code",
    "codium",
    "vscodium",
    "cursor",
    "zed",
    "vim",
    "nvim",
    "neovide",
    "emacs",
    "sublime",
    "jetbrains",
    "libreoffice",
    "soffice",
    "onlyoffice",
    "obsidian",
    "typora",
    "gedit",
    "kate",
    "texteditor",
    "nautilus",
    "dolphin",
    "thunar",
    "evince",
    "okular",
    "papers",
    "thunderbird",
];

/// The names in an app's id: "org.libreoffice.LibreOffice" → org, libreoffice, libreoffice.
fn id_parts(ui: &Ui) -> Vec<String> {
    ui.app
        .as_deref()
        .unwrap_or("")
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

/// Whether the window in front is a payment page, going by its title.
pub fn on_payment_page(ui: &Ui) -> bool {
    !in_terminal(ui)
        && !id_parts(ui).iter().any(|p| DOCUMENT_APPS.contains(&p.as_str()))
        && !title_parts(ui)
            .iter()
            .any(|p| DOCUMENT_EDITORS.contains(&p.as_str()))
        && has_any(&fold(ui.window.as_deref().unwrap_or("")), CHECKOUT_TITLES)
}

/// Whether the keyboard goes to a browser's address bar ("Address line 1" is a field of a form).
pub fn is_address_bar(node: &Node) -> bool {
    let name = fold(&node.name);
    name.contains("address bar") || name.contains("search bar") || name.contains("search or enter address")
}

/// Titles of pages that move money, wherever they are.
const MONEY_TITLES: &[&str] = &[
    "send money",
    "transfer",
    "transfers",
    "payments",
    "payees",
    "transfer money",
    "bank transfer",
    "money transfer",
    "transfer funds",
    "überweisung",
    "virement",
    "transferencia",
    "bonifico",
    "chuyển tiền",
    "chuyển khoản",
];
/// Sites whose titles name a document, and not what the page does.
const DOCUMENT_EDITORS: &[&str] = &[
    "google docs",
    "google sheets",
    "google slides",
    "google keep",
    "overleaf",
];
/// Sites where the word "bank" in a title is what somebody wrote.
const LETTERS: &[&str] = &[
    "gmail",
    "outlook",
    "proton mail",
    "google drive",
    "google calendar",
    "slack",
    "discord",
    "whatsapp",
    "telegram",
    "telegram web",
    "messenger",
    "microsoft teams",
    "google chat",
    "linkedin",
];
/// Words that stand beside a bank's name: "Chase Online", but not "Chase Miller".
const BESIDE_BANK: &[&str] = &[
    "online",
    "bank",
    "banking",
    "mobile",
    "business",
    "private",
    "personal",
    "credit",
    "card",
    "cards",
    "sign",
    "log",
    "in",
    "login",
    "on",
    "to",
    "welcome",
    "my",
    "account",
    "accounts",
    "charles",
    "jpmorgan",
    "investments",
    "uk",
    "us",
    "nl",
    "de",
];

/// The parts of the window's title without the browser's name: "Your order", "Demo Shop".
fn title_parts(ui: &Ui) -> Vec<String> {
    let title = fold(ui.window.as_deref().unwrap_or(""));
    let mut parts: Vec<String> = title
        .split(['|', '–', '—', ':', '·'])
        .flat_map(|p| p.split(" - "))
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    let browser = |p: &String| p.split_whitespace().any(|w| super::policy::BROWSERS.contains(&w));
    if parts.len() > 1 && parts.last().is_some_and(browser) {
        parts.pop();
    }
    parts
}

/// Whether a part of a title is a bank's name, alone or with the words that go with it, or its
/// address: "Chase Online", "Charles Schwab", "secure.chase.com".
fn names_bank(part: &str) -> bool {
    let words: Vec<&str> = part.split_whitespace().collect();
    BANKS.iter().any(|bank| {
        let name: Vec<&str> = bank.split(' ').collect();
        let beside = |rest: &[&str]| rest.iter().all(|w| BESIDE_BANK.contains(w));
        let named = words
            .windows(name.len())
            .enumerate()
            .any(|(i, w)| w == name && beside(&words[..i]) && beside(&words[i + name.len()..]));
        named || words.iter().any(|w| at_address(w, |label| label == *bank))
    })
}

/// Whether one of the labels of an address ("api.stripe.com") is `money`.
fn at_address(word: &str, money: impl Fn(&str) -> bool) -> bool {
    word.contains('.') && word.split(['.', '/', ':', '@']).any(money)
}

/// Whether the app or the site in front is one where any risky press can move money. A site is a
/// part of the title: "Accounts | Bank of America". "Bank holiday plans - Gmail" is a letter.
fn money_place(ui: &Ui) -> bool {
    let names_money = |p: &str| {
        MONEY_APPS
            .iter()
            .any(|m| p == *m || p.starts_with(m) || p.ends_with(m))
    };
    let parts = id_parts(ui);
    if parts
        .iter()
        .any(|p| names_money(p) || p == "cash" || BANKS.contains(&p.as_str()))
    {
        return true;
    }
    if parts.iter().any(|p| DOCUMENT_APPS.contains(&p.as_str())) {
        return false;
    }
    let parts = title_parts(ui);
    let written = parts
        .iter()
        .any(|p| DOCUMENT_EDITORS.contains(&p.as_str()) || LETTERS.contains(&p.as_str()));
    !written
        && parts.iter().any(|p| {
            names_bank(p)
                || has_any(p, MONEY_TITLES)
                || p.split(|c: char| !c.is_alphanumeric()).any(names_money)
        })
}

/// Whether a command line spends money.
fn pays_in_shell(line: &str) -> bool {
    let words: Vec<String> = line
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '`' | ';' | '|' | '&' | '/' | '(' | ')' | '"' | '\'')
        })
        .map(str::to_lowercase)
        .collect();
    // A call to a bank or a payment service: "curl https://api.stripe.com/v1/payouts".
    let calls = words
        .iter()
        .any(|w| matches!(w.as_str(), "curl" | "wget" | "http" | "https" | "xh"));
    let money = |label: &str| MONEY_APPS.contains(&label) || BANKS.contains(&label);
    if calls && words.iter().any(|w| at_address(w, money)) {
        return true;
    }
    words.iter().any(|w| MONEY_PROGRAMS.contains(&w.as_str()))
        && words.iter().any(|w| PAYS.iter().any(|p| w.starts_with(p)))
}

/// Whether the risky step `what` on this screen spends or moves money. It errs on the side of yes:
/// that costs the user a tap, and a no could cost them the money.
pub fn is_payment(ui: &Ui, what: &str) -> bool {
    // A command line is no button: "mv payment.pdf old" pays nothing.
    if what.starts_with("run `") || what.starts_with("type `") {
        return pays_in_shell(what);
    }
    let step = fold(what);
    has_any(&step, PAYMENT)
        || PAYMENT_ANYWHERE.iter().any(|w| step.contains(w))
        || super::aloud::amount(what).is_some()
        || on_payment_page(ui)
        || money_place(ui)
}

/// The keys of a chord as a set, each under one name, so that `shift + del`, `Del+Shift` and
/// `Shift+Delete` are the same. Accepts every spelling the platforms accept.
pub fn keys(chord: &str) -> BTreeSet<String> {
    chord
        .split('+')
        .map(|k| k.to_lowercase().replace([' ', '_', '\t'], ""))
        .filter(|k| !k.is_empty())
        .map(|k| match k.as_str() {
            "return" => "enter".into(),
            "del" => "delete".into(),
            "control" => "ctrl".into(),
            "meta" | "win" | "cmd" => "super".into(),
            _ => k,
        })
        .collect()
}

/// Whether these keys run the line in a terminal, or paste text that may do so.
pub fn runs_in_terminal(keys: &BTreeSet<String>) -> bool {
    let has = |k: &str| keys.contains(k);
    has("enter")
        // Ctrl+J and Ctrl+M are Enter; Ctrl+O runs the line and fetches the next one.
        || has("ctrl") && (has("j") || has("m") || has("o"))
        || has("shift") && has("insert")
        || has("v") && (has("super") || has("ctrl") && has("shift"))
}

/// Whether typing `text` into a terminal runs something: a line break, or a control character
/// that the shell's line editor acts on.
pub fn text_runs_in_terminal(text: &str) -> bool {
    text.contains(|c: char| c.is_control() && c != '\t')
}

/// Whether what has the keyboard on this screen is a terminal.
pub fn in_terminal(ui: &Ui) -> bool {
    ui.terminal_in_front
        || ui.app.as_deref().is_some_and(is_terminal_app)
        || focused(ui).is_some_and(|n| n.role == "terminal")
}

pub fn focused(ui: &Ui) -> Option<&Node> {
    ui.nodes.iter().find(|n| Some(n.id) == ui.focus)
}

/// Whether Enter and Space go into this node as text (or scroll it) instead of pressing it.
pub fn takes_text(node: &Node) -> bool {
    node.states.contains("editable")
        || matches!(
            node.role.as_str(),
            "input" | "terminal" | "document" | "window" | "web" | "list"
        )
}

/// Whether a window class, app id, package or process name is a terminal emulator's.
pub fn is_terminal_app(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    let name = name.strip_suffix(".desktop").unwrap_or(&name);
    TERMINAL_APPS.contains(&name) || TERMINAL_HINTS.iter().any(|h| name.contains(h))
}

const TERMINAL_APPS: &[&str] = &[
    "com.gexperts.tilix",
    "com.raggesilver.blackbox",
    "com.system76.cosmicterm",
    "contour",
    "cool-retro-term",
    "foot",
    "footclient",
    "guake",
    "hyper",
    "org.codeberg.dnkl.foot",
    "org.gnome.console",
    "rio",
    "rxvt",
    "rxvt-unicode",
    "sakura",
    "st",
    "st-256color",
    "tabby",
    "terminator",
    "terminology",
    "tilda",
    "tilix",
    "urxvt",
    "koi8rxterm",
    "uxterm",
    "warp",
    "dev.warp.warp",
    "yakuake",
    "org.kde.yakuake",
];

const TERMINAL_HINTS: &[&str] = &[
    "alacritty",
    "ghostty",
    "kgx",
    "kitty",
    "konsole",
    "ptyxis",
    "terminal",
    "termux",
    "wezterm",
    "xterm",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_escapes_once_and_keeps_ordinary_text() {
        let once = printable("a\u{1b}[2K\r\nb\u{202e}");
        assert_eq!(once, "a\\u{1b}[2K\\r\\nb\\u{202e}");
        assert_eq!(printable(&once), once);
        for text in ["Xóa \"thư\"", "删除", "👨\u{200d}👩", "C:\\x"] {
            assert_eq!(printable(text), text);
        }
        assert_eq!(printable_lines("1. a\n2. b\r"), "1. a\n2. b\\r");
    }

    #[test]
    fn terminal_apps_are_known_by_class_package_and_process() {
        for name in [
            "foot",
            "Alacritty",
            "org.codeberg.dnkl.foot.desktop",
            "gnome-terminal-",
        ] {
            assert!(is_terminal_app(name), "{name}");
        }
        for name in [
            "",
            "chromium",
            "com.slack",
            "footage",
            "steam",
            "org.gnome.Nautilus",
        ] {
            assert!(!is_terminal_app(name), "{name}");
        }
    }
}
