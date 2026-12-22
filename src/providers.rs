//! Почтовые сервисы с доступом по IMAP.

/// (название, сервер, домены)
pub const PROVIDERS: &[(&str, &str, &[&str])] = &[
    ("Gmail", "imap.gmail.com", &["gmail.com", "googlemail.com"]),
    ("Mail.ru", "imap.mail.ru", &["mail.ru", "inbox.ru", "list.ru", "bk.ru", "internet.ru", "xmail.ru"]),
    ("Яндекс", "imap.yandex.ru", &["yandex.ru", "ya.ru", "yandex.com", "yandex.by", "yandex.kz", "narod.ru"]),
    ("Outlook", "outlook.office365.com", &["outlook.com", "hotmail.com", "live.com", "live.ru", "msn.com", "outlook.es", "hotmail.es", "hotmail.fr", "hotmail.de"]),
    ("Yahoo", "imap.mail.yahoo.com", &["yahoo.com", "ymail.com", "rocketmail.com", "yahoo.co.uk", "yahoo.es", "yahoo.fr", "yahoo.de", "yahoo.com.ar", "yahoo.com.br"]),
    ("AOL", "imap.aol.com", &["aol.com"]),
    ("iCloud", "imap.mail.me.com", &["icloud.com", "me.com", "mac.com"]),
    ("Rambler", "imap.rambler.ru", &["rambler.ru", "lenta.ru", "autorambler.ru", "ro.ru", "rambler.ua"]),
    ("Zoho", "imap.zoho.com", &["zoho.com", "zohomail.com"]),
    ("Zoho EU", "imap.zoho.eu", &["zoho.eu", "zohomail.eu"]),
    ("GMX", "imap.gmx.com", &["gmx.com", "gmx.us"]),
    ("GMX DE", "imap.gmx.net", &["gmx.net", "gmx.de", "gmx.at", "gmx.ch"]),
    ("Web.de", "imap.web.de", &["web.de"]),
    ("Mail.com", "imap.mail.com", &["mail.com", "email.com", "usa.com"]),
    ("Fastmail", "imap.fastmail.com", &["fastmail.com", "fastmail.fm"]),
    ("Posteo", "posteo.de", &["posteo.de", "posteo.net"]),
    ("Mailbox.org", "imap.mailbox.org", &["mailbox.org"]),
    ("UKR.NET", "imap.ukr.net", &["ukr.net"]),
    ("QQ", "imap.qq.com", &["qq.com", "foxmail.com"]),
    ("163", "imap.163.com", &["163.com"]),
    ("126", "imap.126.com", &["126.com"]),
    ("Sina", "imap.sina.com", &["sina.com"]),
    ("Naver", "imap.naver.com", &["naver.com"]),
    ("Daum", "imap.daum.net", &["daum.net", "hanmail.net"]),
    ("Seznam", "imap.seznam.cz", &["seznam.cz", "email.cz", "post.cz"]),
    ("Centrum", "imap.centrum.cz", &["centrum.cz"]),
    ("WP", "imap.wp.pl", &["wp.pl"]),
    ("O2 PL", "poczta.o2.pl", &["o2.pl", "tlen.pl"]),
    ("Onet", "imap.poczta.onet.pl", &["onet.pl", "op.pl", "vp.pl"]),
    ("Interia", "poczta.interia.pl", &["interia.pl"]),
    ("T-Online", "secureimap.t-online.de", &["t-online.de"]),
    ("Orange", "imap.orange.fr", &["orange.fr", "wanadoo.fr"]),
    ("Free.fr", "imap.free.fr", &["free.fr"]),
    ("La Poste", "imap.laposte.net", &["laposte.net"]),
    ("Virgilio", "in.virgilio.it", &["virgilio.it"]),
    ("Tiscali", "imap.tiscali.it", &["tiscali.it"]),
    ("BOL", "imap.bol.com.br", &["bol.com.br"]),
    ("Terra", "imap.terra.com.br", &["terra.com.br"]),
    ("Comcast", "imap.comcast.net", &["comcast.net"]),
    ("AT&T", "imap.mail.att.net", &["att.net"]),
    ("BT", "mail.btinternet.com", &["btinternet.com"]),
    ("Virgin Media", "imap.virginmedia.com", &["virginmedia.com"]),
    ("Ziggo", "imap.ziggo.nl", &["ziggo.nl"]),
    ("Bluewin", "imaps.bluewin.ch", &["bluewin.ch"]),
    ("Inbox.lv", "mail.inbox.lv", &["inbox.lv"]),
];
/// Опечатки ищем только среди самых частых: редкие домены слишком похожи друг на друга.
pub const POPULAR: &[&str] = &["Gmail", "Mail.ru", "Яндекс", "Outlook", "Yahoo", "iCloud", "Rambler"];

pub fn host_of(domain: &str) -> Option<&'static str> {
    PROVIDERS.iter().find(|(_, _, domains)| domains.contains(&domain)).map(|(_, host, _)| *host)
}

pub fn is_microsoft(domain: &str) -> bool {
    host_of(domain) == Some("outlook.office365.com")
}
