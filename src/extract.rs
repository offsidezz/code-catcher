//! Поиск кода подтверждения в тексте письма.

use crate::pattern::Pattern;

/// Слова, рядом с которыми стоит код.
static KEYWORDS: Pattern = Pattern(concat!(
    r"(?i)(код|пароль|одноразов|подтвержд|проверочн|авторизац|вход[ау]?\b|",
    r"\bcode\b|passcode|password|\botp\b|\bpin\b|verif|confirm|one[- ]time|",
    r"security|sign[- ]?in|log[- ]?in|2fa|steam guard)",
));
/// Явное «вот он, код»: прямо перед кандидатом.
static STRONG: Pattern = Pattern(concat!(
    r"(?i)(код(а|ом)?|пароль|\bcode\b|passcode|password|\botp\b|\bpin\b)",
    r"[^.\n\d]{0,40}?(:|—|–|-|\bis\b|\bэто\b)?\s*$",
));
/// Перед числом стоит то, что делает его не кодом.
static NOT_CODE_BEFORE: Pattern = Pattern(concat!(
    r"(?i)(№|#|заказ\w*|order|счет\w*|счёт\w*|invoice|договор\w*|артикул|тел\.?|phone|",
    r"индекс|инн|\$|€|₽|промокод\w*|promo\s*code|coupon|купон\w*|скидк\w*|",
    r"\+\d{1,3}[\s(-]*)\s*[:№#]?\s*$",
));
static NOT_CODE_AFTER: Pattern = Pattern(r"(?i)^\s*(₽|руб|р\.|\$|€|%|год|г\.|лет|шт|мин|сек|час|дн|px|kb|mb|гб|km|км)");
// Коды с буквами берём только там, где письмо прямо говорит «код: …», иначе за код сойдёт любое слово.
static CODE_WORD: Pattern = Pattern(r"(?i)\b(?:код(?:а|ом)?|пароль|code|passcode|password|otp|pin|c[oó]digo|codice|kod)\b");
/// Три записи: «: КОД», «is КОД» и код на следующей строке. Группы: ABC-DEF, sunny-river-moon или одно слово.
macro_rules! explicit {
    ($before:literal, $after:literal) => {
        Pattern(concat!($before, r"([A-ZА-ЯЁ0-9]{2,6}(?:-[A-ZА-ЯЁ0-9]{2,6}){1,3}|[a-z]{2,12}(?:-[a-z]{2,12}){2,5}|[^\W_]{4,12})", $after))
    };
}
static EXPLICIT: [Pattern; 3] = [
    explicit!(r"^\s*[:—–]\s*", r"(?:[\s.,;!)]|$)"),
    explicit!(r"^\s(?i:is|это|es|è|ist|est)\s+", r"(?:[\s.,;!)]|$)"),
    explicit!(r"^\n", r"(?:\n|$)"),
];
/// «Код ошибки», «промокод», «QR-код» и подобное кодом входа не являются.
static OTHER_CODE: Pattern = Pattern(concat!(
    r"(?i)(promo|coupon|discount|voucher|gift|referral|zip|postal|error|qr|bar|source|tracking|country|",
    r"скидочн\w*|почтов\w*|qr-|штрих-?)[\s-]*$",
));
static OTHER_GAP: Pattern = Pattern(r"(?i)ошибк|скидк|товар|заказ|отслежив|error|order|discount");
static ERROR_BEFORE: Pattern = Pattern(r"(?i)(код\w*\s+ошибк\w*|error\s+code)[^\n\w]*\n?$");
static DURATION: Pattern = Pattern(r"(?i)^\d+(st|nd|rd|th|s|m|h|d|min\w*|sec\w*|hours?|days?|мин\w*|сек\w*|час\w*|дн\w*|ч|руб\w*|usd|eur)$");

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn starts_with_ci(text: &[u8], prefix: &str) -> bool {
    text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// Имя тега из списка в начале `rest`, после которого слово кончается.
fn tag_name<'a>(rest: &str, names: &[&'a str]) -> Option<&'a str> {
    names.iter().copied().find(|name| {
        starts_with_ci(rest.as_bytes(), name) && !rest[name.len()..].starts_with(is_word)
    })
}

/// Заменить теги `<имя ...>`. Пустой список имён: любые теги.
pub fn replace_tags(text: &str, names: &[&str], spaces: bool, to: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let inner = &rest[open + 1..];
        let name = if spaces { inner.trim_start() } else { inner };
        let fits = if names.is_empty() { !inner.starts_with('>') } else { tag_name(name, names).is_some() };
        if !fits {
            out.push_str(&rest[..open + 1]);
            rest = inner;
            continue;
        }
        // без закрывающей скобки дальше тегов быть не может
        let Some(close) = inner.find('>') else { break };
        out.push_str(&rest[..open]);
        out.push_str(to);
        rest = &inner[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Убрать элементы целиком, вместе с содержимым.
pub fn remove_elements(text: &str, names: &[&str], spaces: bool, to: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut endless: Vec<&str> = Vec::new(); // у этих тегов закрывающего дальше нет
    while let Some(open) = rest.find('<') {
        let inner = &rest[open + 1..];
        let end = tag_name(inner, names).filter(|name| !endless.contains(name)).and_then(|name| {
            let found = closing_tag(&inner[name.len()..], name, spaces);
            if found.is_none() {
                endless.push(name);
            }
            found.map(|end| name.len() + end)
        });
        match end {
            Some(end) => {
                out.push_str(&rest[..open]);
                out.push_str(to);
                rest = &inner[end..];
            }
            None => {
                out.push_str(&rest[..open + 1]);
                rest = inner;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Где кончается ближайший `</имя>`.
fn closing_tag(text: &str, name: &str, spaces: bool) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find("</") {
        let start = from + at + 2;
        if starts_with_ci(&text.as_bytes()[start..], name) {
            let tail = &text[start + name.len()..];
            let trimmed = if spaces { tail.trim_start() } else { tail };
            if trimmed.starts_with('>') {
                return Some(text.len() - trimmed.len() + 1);
            }
        }
        from = start;
    }
    None
}

fn remove_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("<!--") {
        let Some(close) = rest[open + 4..].find("-->") else { break };
        out.push_str(&rest[..open]);
        out.push(' ');
        rest = &rest[open + 4 + close + 3..];
    }
    out.push_str(rest);
    out
}

pub fn html_to_text(source: &str) -> String {
    const LINES: &[&str] = &[
        "br", "/p", "/div", "/tr", "/h0", "/h1", "/h2", "/h3", "/h4", "/h5", "/h6", "/h7", "/h8", "/h9", "/li", "/table",
    ];
    let text = remove_elements(source, &["script", "style", "head", "title"], false, " ");
    let text = remove_comments(&text);
    let text = replace_tags(&text, LINES, false, "\n");
    let text = replace_tags(&text, &["/td", "/th"], false, " ");
    let text = replace_tags(&text, &[], false, "");
    htmlize::unescape(text).into_owned()
}

/// Убрать ссылки и адреса, невидимые знаки и лишние пробелы.
pub fn clean(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let space = rest.len() - rest.trim_start().len();
        plain.push_str(&rest[..space]);
        rest = &rest[space..];
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        clean_word(&rest[..end], &mut plain);
        rest = &rest[end..];
    }

    let mut out = String::with_capacity(plain.len());
    let (mut line, mut space) = (false, false);
    for c in plain.chars() {
        match c {
            '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{ad}' | '\u{34f}' => {}
            '\n' => line = true,
            c if c.is_whitespace() => space = true,
            c => {
                if !out.is_empty() && (line || space) {
                    out.push(if line { '\n' } else { ' ' });
                }
                (line, space) = (false, false);
                out.push(c);
            }
        }
    }
    out
}

/// Слово без пробелов: ссылку вырезаем до конца, адрес почты по домен.
fn clean_word(word: &str, out: &mut String) {
    let link = |text: &str| {
        ["https://", "http://", "www."].iter().any(|p| text.starts_with(p) && text.len() > p.len())
    };
    let mut rest = word;
    while !rest.is_empty() {
        if link(rest) {
            out.push(' ');
            return;
        }
        if let Some(end) = address_end(rest) {
            out.push(' ');
            rest = &rest[end..];
            continue;
        }
        // адресов дальше нет, осталась разве что ссылка в середине слова
        let next = rest.char_indices().skip(1).map(|(i, _)| i).find(|&i| link(&rest[i..]));
        match next {
            Some(at) => {
                out.push_str(&rest[..at]);
                rest = &rest[at..];
            }
            None => {
                out.push_str(rest);
                return;
            }
        }
    }
}

/// Конец адреса почты, если слово с него начинается.
fn address_end(word: &str) -> Option<usize> {
    // последняя точка, за которой идёт зона (.com), и собака с именем перед ней
    let dot = word.rmatch_indices('.').map(|(i, _)| i).find(|i| word[i + 1..].starts_with(is_word))?;
    word.rmatch_indices('@').find(|(at, _)| *at > 0 && at + 1 < dot)?;
    let zone = &word[dot + 1..];
    Some(dot + 1 + zone.find(|c| !is_word(c)).unwrap_or(zone.len()))
}

struct Candidate {
    start: usize,
    end: usize,
    raw: String,
}

/// Похожие на код куски текста.
fn candidates(text: &[char]) -> Vec<Candidate> {
    let upper = |c: &char| c.is_ascii_uppercase() || c.is_ascii_digit();
    let run = |from: usize, fits: &dyn Fn(&char) -> bool| {
        text.get(from..).map_or(0, |rest| rest.iter().take_while(|c| fits(c)).count())
    };
    let digits = |from: usize| run(from, &|c| c.is_ascii_digit());
    let ends = |end: usize| match text.get(end) {
        None => true,
        Some(c) if is_word(*c) || "/\\@=&".contains(*c) => false,
        Some(c) => !(".,:-".contains(*c) && text.get(end + 1).is_some_and(|c| c.is_numeric())),
    };
    let length = |at: usize| -> Option<usize> {
        if text[at..].starts_with(&['G', '-']) {
            let len = digits(at + 2);
            if (5..=8).contains(&len) && ends(at + 2 + len) {
                return Some(2 + len); // Google
            }
        }
        let len = digits(at);
        if len == 3 && matches!(text.get(at + 3), Some(' ' | '-')) && digits(at + 4) == 3 && ends(at + 7) {
            return Some(7); // 123 456
        }
        if (4..=8).contains(&len) && ends(at + len) {
            return Some(len); // обычный
        }
        let len = run(at, &upper);
        let part = &text[at..at + len];
        let mixed = part.iter().any(char::is_ascii_digit) && part.iter().any(char::is_ascii_uppercase);
        if (5..=8).contains(&len) && mixed && ends(at + len) {
            return Some(len); // Steam и подобные
        }
        if (3..=4).contains(&len) && text.get(at + len) == Some(&'-') {
            let second = run(at + len + 1, &upper);
            if (3..=4).contains(&second) && ends(at + len + 1 + second) {
                return Some(len + 1 + second); // ABC-DEF
            }
        }
        None
    };

    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let open = upper(&text[at]) && (at == 0 || !(is_word(text[at - 1]) || ".,/\\@=&?:+-".contains(text[at - 1])));
        match length(at).filter(|_| open) {
            Some(len) => {
                found.push(Candidate { start: at, end: at + len, raw: text[at..at + len].iter().collect() });
                at += len;
            }
            None => at += 1,
        }
    }
    found
}

/// Код с буквами после слова «код»: (промежуток, код, где он кончается).
fn after_word(text: &str) -> Option<(&str, &str, usize)> {
    let letter = |c: char| c.is_alphanumeric() && !c.is_numeric();
    let gaps = text.char_indices().map(|(at, c)| (at, !".:\n".contains(c))).chain([(text.len(), false)]);
    for (at, more) in gaps.take(46) {
        for (kind, pattern) in EXPLICIT.iter().enumerate() {
            let Some(raw) = pattern.get().captures(&text[at..]).and_then(|found| found.get(1)) else { continue };
            let code = raw.as_str();
            let mixed = code.contains('-') || code.chars().any(char::is_numeric) && code.chars().any(letter);
            let upper = |c: char| matches!(c, 'A'..='Z' | 'А'..='Я' | 'Ё');
            // слово без цифр годится только большими буквами после двоеточия
            if mixed || kind == 0 && code.chars().count() <= 8 && code.chars().all(upper) {
                return Some((&text[..at], code, at + raw.end()));
            }
        }
        if !more {
            break;
        }
    }
    None
}

/// (код, уверенность) для кодов с буквами.
fn explicit(text: &str) -> Vec<(String, i32)> {
    let (mut found, mut from) = (Vec::new(), 0);
    while let Some(word) = CODE_WORD.get().find_at(text, from) {
        from = word.end();
        let Some((gap, raw, end)) = after_word(&text[word.end()..]) else { continue };
        from += end;
        let before: Vec<char> = text[..word.start()].chars().rev().take(20).collect();
        let before: String = before.into_iter().rev().collect();
        if OTHER_CODE.get().is_match(&before) || OTHER_GAP.get().is_match(gap) || DURATION.get().is_match(raw) {
            continue;
        }
        if raw.chars().any(|c| c.is_alphanumeric() && !c.is_numeric()) {
            // строчные чаще оказываются логином, поэтому числовой код рядом важнее
            found.push((raw.to_string(), if raw == raw.to_uppercase() { 6 } else { 5 }));
        }
    }
    found
}

fn tail(text: &[char], count: usize) -> String {
    text[text.len().saturating_sub(count)..].iter().collect()
}

/// Код из письма или None, если уверенности нет.
pub fn find_code(subject: &str, body: &str) -> Option<String> {
    let subject = clean(subject);
    let body: String = clean(body).chars().take(8000).collect();
    if !KEYWORDS.get().is_match(&format!("{subject}\n{body}")) {
        return None;
    }

    let mut best: Option<(i32, String)> = None;
    let mut offer = |score: i32, code: String| {
        if best.as_ref().is_none_or(|(top, _)| score > *top) {
            best = Some((score, code));
        }
    };
    for (part, bonus) in [(&subject, 2), (&body, 0)] {
        for (raw, score) in explicit(part) {
            offer(score + bonus, raw);
        }
        let chars: Vec<char> = part.chars().collect();
        for Candidate { start, end, raw } in candidates(&chars) {
            let before = &chars[start.saturating_sub(90)..start];
            let after: String = chars[end..].iter().take(90).collect();
            if NOT_CODE_BEFORE.get().is_match(&tail(before, 25)) || NOT_CODE_AFTER.get().is_match(&after) || ERROR_BEFORE.get().is_match(&tail(before, 90)) {
                continue;
            }
            let strong = STRONG.get().is_match(&tail(before, 60));
            let mut score = bonus;
            if strong {
                score += 6;
            } else if KEYWORDS.get().is_match(&tail(before, 90)) {
                score += 3;
            } else if KEYWORDS.get().is_match(&after) {
                score += 2;
            }
            // код крупно, отдельной строкой
            if before.last().is_none_or(|c| *c == '\n') && (after.is_empty() || after.starts_with('\n')) {
                score += 2;
            }
            if raw.starts_with("G-") {
                score += 4;
            }
            if raw.bytes().all(|b| b.is_ascii_digit()) {
                if raw.len() == 6 {
                    score += 1;
                }
                // скорее всего это год
                if raw.len() == 4 && ("1990"..="2099").contains(&raw.as_str()) && !strong {
                    score -= 4;
                }
            } else if !raw.bytes().any(|b| b.is_ascii_digit()) {
                continue;
            }
            if score >= 3 {
                offer(score, raw);
            }
        }
    }

    let code = best?.1;
    let bytes = code.as_bytes();
    if bytes.len() == 7 && matches!(bytes[3], b' ' | b'-') && bytes.iter().filter(|b| b.is_ascii_digit()).count() == 6 {
        return Some(format!("{}{}", &code[..3], &code[4..]));
    }
    Some(code.strip_prefix("G-").map_or(code.clone(), str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOUND: &[(&str, &str, &str)] = &[
        ("482913 — ваш код подтверждения", "", "482913"),
        ("Вход в аккаунт", "Ваш код: 7741. Никому его не сообщайте.", "7741"),
        ("Your verification code", "Use this code to sign in:\n\n093 551\n\nIt expires in 10 minutes.", "093551"),
        ("Google", "G-482910 is your Google verification code.", "482910"),
        ("Steam Guard", "Here is the Steam Guard code you need to login:\n\nXK4P9\n\n", "XK4P9"),
        ("Подтверждение", "Код подтверждения: QWERTY", "QWERTY"),
        ("Sign in to GitHub", "Here is your authentication code\n\n55120934\n\n© 2026 GitHub", "55120934"),
        ("Яндекс ID", "Здравствуйте!\nВведите этот код для входа\n\n318-204\n\nС уважением, команда 2026 года", "318204"),
        ("Код 5521", "Для подтверждения заказа №884213 на сумму 4500 ₽ используйте код из темы", "5521"),
        ("Ваш одноразовый пароль", "Пароль: 2025. Действует 5 минут.", "2025"),
        ("Your code", "Your verification code is A7K9Q2", "A7K9Q2"),
        ("Steam Guard", "Your Steam Guard code: 5GH2K", "5GH2K"),
        ("Steam", "Login code for ivan22:\nRTVPK\nThis email was generated", "RTVPK"),
        ("Steam", "Here is the Steam Guard code you need to login:\nRTVPK\nThis email", "RTVPK"),
        ("Код", "Ваш код подтверждения: XK4-9PL", "XK4-9PL"),
        ("Slack", "Your confirmation code: ABC-DEF", "ABC-DEF"),
        ("Slack", "Your confirmation code\nABC-DEF\nIgnore this", "ABC-DEF"),
        ("Code", "verification code: a8f3kz.", "a8f3kz"),
        ("Notion", "Your login code\nsunny-river-moon-lamp", "sunny-river-moon-lamp"),
        ("Код", "Код для входа: АБ12ВГ", "АБ12ВГ"),
        ("Código", "Tu código de verificación es K7M2PX", "K7M2PX"),
        ("Google", "Enter this code: G-482913", "482913"),
        ("Код", "Ваш код: 482 913", "482913"),
        ("Код", "Код для пользователя: ivan22\n482913", "482913"),
    ];
    const IGNORED: &[(&str, &str)] = &[
        ("Скидки недели", "Промокод SALE2026 даёт скидку 20%"),
        ("Заказ №123456 отправлен", "Трек-номер уточняйте по телефону +7 900 123-45-67"),
        ("Security alert", "A new sign-in on your account on 21.12.2026. If this was you, ignore this email."),
        ("Выписка", "Баланс 15000 руб, за 2026 год. Войдите в личный кабинет: https://bank.ru/login?id=99887766"),
        ("Привет", "Встретимся в 1800 у метро"),
        ("Sign in", "Your code expires in: 10min"),
        ("Welcome", "Your code is ready. Please open the application"),
        ("Вход", "Промокод: SALE20. Подтвердите вход"),
        ("Confirm", "Promo code: SAVE20 for your sign-in"),
        ("Вход", "Код ошибки: ABC-123"),
        ("Sign in", "Error code: 504123"),
        ("Код", "Введите код для входа в аккаунт GOOGLE"),
        ("Password", "Your password was changed. Sign in to well-known-web-site"),
        ("Login", "New sign-in\nWINDOWS\nCHROME"),
    ];

    #[test]
    fn found() {
        for (subject, body, expected) in FOUND {
            assert_eq!(find_code(subject, body).as_deref(), Some(*expected), "{subject}: {body}");
        }
    }

    #[test]
    fn ignored() {
        for (subject, body) in IGNORED {
            assert_eq!(find_code(subject, body), None, "{subject}: {body}");
        }
    }

    #[test]
    fn html() {
        let text = html_to_text("<head><style>.a{color:#112233}</style></head><p>Ваш&nbsp;код</p><!-- 999 --><h1><b>44</b><b>0192</b></h1>");
        assert_eq!(find_code("Код подтверждения", &text).as_deref(), Some("440192"));
        assert_eq!(remove_elements("a<SCRIPT x>1</script >b", &["script"], true, ""), "ab");
        assert_eq!(replace_tags("a< META x>b<metal>", &["meta"], true, ""), "ab<metal>");
    }
}
