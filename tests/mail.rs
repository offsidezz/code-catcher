//! Проверки на почтовом сервере, который живёт прямо в тесте.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use codecatcher::accounts::{server_for, typo_of, AccountStore, Secret};
use codecatcher::agent::Agent;
use codecatcher::browse::{decode_folder, parse_folders, read_message, safe_name, Browser};
use codecatcher::extract::find_code;
use codecatcher::imap::{Imap, Reply};
use codecatcher::mail::{parse_message, Found, Mailbox};
use codecatcher::providers::PROVIDERS;
use codecatcher::util::now;
use codecatcher::{config, error::Error};
use serde_json::{json, Value};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("codecatcher-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---------------- разбор писем ----------------
const LETTER: &str = "From: =?utf-8?B?0KHQtdGA0LLQuNGB?= <no-reply@example.com>\r\nTo: Me <me@a.com>, b@c.com\r\n\
Subject: =?utf-8?B?0JrQvtC0INC/0L7QtNGC0LLQtdGA0LbQtNC10L3QuNGP?=\r\nReply-To: <help@example.com>\r\n\
Message-ID: <1@example.com>\r\nReferences: <0@a>\r\n <00@a>\r\n\
List-Unsubscribe: <mailto:u@x.com?subject=stop>,\r\n <https://x.com/u?a=1>\r\nList-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n\
MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=B\r\n\r\n\
--B\r\nContent-Type: text/html; charset=windows-1251\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n\
<meta http-equiv=3D\"refresh\" content=3D\"0;url=3Dhttp://x\"><script>1</script><p>=C2=E0=F8 =EA=EE=E4</p><img src=3D\"cid:pic\"><h1><b>44</b><b>0192</b></h1>\r\n\
--B\r\nContent-Type: image/png\r\nContent-ID: <pic>\r\nContent-Transfer-Encoding: base64\r\n\r\nAAEC\r\n\
--B\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"..\\\\..\\\\evil.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\r\nYWJj\r\n--B--\r\n";

#[test]
fn letter_with_code() {
    let (sender, subject, body) = parse_message(LETTER.as_bytes());
    assert_eq!((sender.as_str(), subject.as_str()), ("Сервис", "Код подтверждения"));
    assert_eq!(find_code(&subject, &body).as_deref(), Some("440192"));
}

#[test]
fn letter_for_reading() {
    let message = read_message(LETTER.as_bytes(), &Default::default()).unwrap();
    let html = message["html"].as_str().unwrap();
    assert!(html.starts_with("<p>Ваш код</p>"), "{html}");
    assert!(!html.contains("<meta") && !html.contains("<script") && html.contains("data:image/png;base64,AAEC"));
    assert_eq!(message["code"], "440192");
    assert_eq!(message["to"], "Me <me@a.com>, b@c.com");
    assert_eq!(message["reply_to"], "help@example.com");
    assert_eq!((&message["message_id"], &message["references"]), (&json!("<1@example.com>"), &json!("<0@a> <00@a>")));
    assert_eq!(message["unsubscribe"]["kind"], "post");
    let files = message["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["size"], 3);
    assert!(!safe_name(files[0]["name"].as_str().unwrap()).contains('\\'));
}

#[test]
fn file_names() {
    for (name, safe) in [("a:b?.txt", "a_b_.txt"), ("CON.txt", "_CON.txt"), ("com1", "_com1"), (" . ", "_"), ("отчёт.pdf", "отчёт.pdf")] {
        assert_eq!(safe_name(name), safe);
    }
}

#[test]
fn gmail_folders() {
    let mut listing: Vec<Reply> = [
        r#"* LIST (\HasNoChildren) "/" "INBOX""#,
        r#"* LIST (\HasChildren \Noselect) "/" "[Gmail]""#,
        r#"* LIST (\HasNoChildren \Trash) "/" "[Gmail]/&BBoEPgRABDcEOAQ9BDA-""#,
        r#"* LIST (\All \HasNoChildren) "/" "[Gmail]/&BBIEQQRP- &BD8EPgRHBEIEMA-""#,
        r#"* LIST (\HasNoChildren \Junk) "|" Spam"#,
        r#"* LIST (\HasNoChildren) "/" "My \"shop\"""#,
    ].iter().map(|line| Reply { text: line.to_string(), data: vec![] }).collect();
    listing.push(Reply { text: r#"* LIST () "\\" "#.into(), data: vec![b"zz literal".to_vec()] });
    let folders = parse_folders(&listing, true);
    let roles: Vec<_> = folders.iter().map(|f| f.role).collect();
    assert_eq!(roles, ["inbox", "category", "category", "category", "all", "junk", "trash", "custom", "custom"]);
    assert_eq!(folders[7].id, "My \"shop\"");
    assert_eq!(folders[8].id, "zz literal");
    assert_eq!(decode_folder("&BBoEPgRABDcEOAQ9BDA-"), "Корзина");
    assert_eq!(decode_folder("A&-B"), "A&B");
}

// ---------------- ящики и настройки ----------------
#[test]
fn servers_and_typos() {
    assert!(PROVIDERS.len() > 40);
    for (address, host) in [("x@bk.ru", "imap.mail.ru"), ("x@ya.ru", "imap.yandex.ru"), ("a@Yandex.com", "imap.yandex.ru"), ("a@example.org", "imap.example.org")] {
        assert_eq!(server_for(address), host);
    }
    assert_eq!(typo_of("me@yadex.ru").as_deref(), Some("me@yandex.ru"));
    assert_eq!(typo_of("me@gmial.com").as_deref(), Some("me@gmail.com"));
    assert_eq!(typo_of("me@example.com"), None);
    for domain in PROVIDERS.iter().flat_map(|p| p.2) {
        assert_eq!(typo_of(&format!("a@{domain}")), None);
    }
}

#[test]
fn password_is_encrypted_and_flags_are_kept() {
    let folder = Folder::new("accounts");
    let store = AccountStore::new(folder.0.join("accounts.json"));
    store.add("a@gmail.com", "secretpass", "imap.gmail.com", "password").unwrap();
    store.set_watch("a@gmail.com", false).unwrap();
    assert!(!std::fs::read_to_string(&store.path).unwrap().contains("secretpass"));
    let account = store.find("a@gmail.com").unwrap();
    assert_eq!(account.password().unwrap(), "secretpass");
    assert!(!account.watch());
    store.set_extra("a@gmail.com", "name", "Рабочая").unwrap();
    store.add("A@gmail.com", "other", "imap.gmail.com", "password").unwrap();
    assert_eq!(store.load().unwrap().len(), 1);
    // новый пароль не стирает имя и не включает уведомления обратно
    let account = store.find("A@gmail.com").unwrap();
    assert_eq!((account.password().unwrap().as_str(), account.extra("name"), account.watch()), ("other", "Рабочая", false));
}

#[test]
fn settings_are_limited_and_survive_junk() {
    let folder = Folder::new("settings");
    let saved = config::save(&folder.0, &json!({
        "interval": 1, "hidden_tabs": ["look"], "unknown": 1, "popup": "да", "colors": {"bg": "red", "text": "#123456"},
    })).unwrap();
    assert_eq!((&saved["interval"], &saved["hidden_tabs"]), (&json!(1.0), &json!(["look"])));
    assert_eq!((&saved["popup"], &saved["colors"]["bg"], &saved["colors"]["text"]), (&json!(true), &json!("#000000"), &json!("#123456")));
    assert!(!saved.contains_key("unknown"));
    std::fs::write(folder.0.join("settings.json"), "{broken").unwrap();
    assert_eq!(config::load(&folder.0)["interval"], 10.0);
}

#[test]
fn same_code_is_kept_once() {
    let folder = Folder::new("agent");
    let agent = std::sync::Arc::new(Agent::new(&folder.0));
    let item = Found {
        code: "123456".into(), sender: "Shop".into(), subject: "Code".into(), account: "a@gmail.com".into(),
        received: now() as i64, fresh: true, ..Found::default()
    };
    let settings = config::defaults();
    agent.add_code(&item, false, &settings);
    agent.add_code(&item, false, &settings);
    assert_eq!(agent.codes().len(), 1);
}

// ---------------- почтовый сервер ----------------
type Mail = BTreeMap<u32, (i64, Vec<u8>)>;

#[derive(Default)]
struct Server {
    mail: Mutex<BTreeMap<String, Mail>>,
    log: Mutex<Vec<String>>,
    /// Оборвать соединение на этой команде, один раз.
    drop_on: Mutex<Option<&'static str>>,
    capabilities: &'static str,
}

impl Server {
    fn put(&self, folder: &str, uid: u32, code: &str, age: i64) {
        let raw = format!("From: Shop <a@b.com>\r\nSubject: Your verification code\r\n\r\nYour code: {code}\r\n");
        self.mail.lock().unwrap().entry(folder.into()).or_default().insert(uid, (now() as i64 - age, raw.into_bytes()));
    }

    fn connect(self: &Arc<Self>) -> codecatcher::error::Result<Imap> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = self.clone();
        std::thread::spawn(move || server.talk(listener.accept().unwrap().0));
        let mut imap = Imap::over(Box::new(TcpStream::connect(address).unwrap()))?;
        imap.login("me@a.com", &Secret::Password("p\"w".into()))?;
        Ok(imap)
    }

    fn talk(&self, stream: TcpStream) {
        let mut input = BufReader::new(stream.try_clone().unwrap());
        let mut out = stream;
        let mut folder = String::new();
        let _ = out.write_all(b"* OK hello\r\n");
        loop {
            let mut line = String::new();
            if input.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let mut line = line.trim_end().to_string();
            if let Some(size) = line.strip_suffix('}').and_then(|l| l.rsplit_once('{')).map(|(_, n)| n.parse().unwrap()) {
                out.write_all(b"+ go\r\n").unwrap();
                let mut data = vec![0; size];
                input.read_exact(&mut data).unwrap();
                let mut rest = String::new();
                input.read_line(&mut rest).unwrap();
                line = format!("{line} {}", String::from_utf8(data).unwrap());
            }
            let (tag, command) = line.split_once(' ').unwrap();
            self.log.lock().unwrap().push(command.into());
            if self.drop_on.lock().unwrap().take_if(|word| command.contains(*word)).is_some() {
                return;
            }
            let all = self.mail.lock().unwrap();
            let empty = Mail::new();
            if let Some(name) = command.strip_prefix("EXAMINE ").or(command.strip_prefix("SELECT ")) {
                folder = name.trim_matches('"').into();
            }
            let mail = all.get(&folder).unwrap_or(&empty);
            let mut reply = String::new();
            if command == "CAPABILITY" {
                reply = format!("* CAPABILITY IMAP4rev1 {}\r\n", self.capabilities);
            } else if command.starts_with("LIST") {
                reply = "* LIST (\\HasNoChildren) \"/\" INBOX\r\n* LIST (\\Junk) \"/\" Spam\r\n* LIST (\\Trash) \"/\" \"Bin 1\"\r\n".into();
            } else if let Some(what) = command.strip_prefix("UID SEARCH ") {
                let mut uids: Vec<u32> = mail.keys().copied().collect();
                if let Some(first) = what.strip_prefix("UID ").and_then(|w| w.strip_suffix(":*")) {
                    let first: u32 = first.parse().unwrap();
                    // настоящий сервер на «n:*» всегда отдаёт хотя бы последнее письмо
                    let new: Vec<u32> = uids.iter().copied().filter(|u| *u >= first).collect();
                    uids = if new.is_empty() { uids.last().copied().into_iter().collect() } else { new };
                }
                reply = format!("* SEARCH{}\r\n", uids.iter().map(|u| format!(" {u}")).collect::<String>());
            } else if let Some(rest) = command.strip_prefix("UID FETCH ") {
                let (uids, what) = rest.split_once(' ').unwrap();
                assert!(!what.contains("BODY["), "письмо не должно помечаться прочитанным");
                for uid in uids.split(',').map(|u| u.parse::<u32>().unwrap()) {
                    let Some((stamp, raw)) = mail.get(&uid) else { continue };
                    let raw = String::from_utf8(raw.clone()).unwrap();
                    let date = internal_date(*stamp);
                    reply += &if what.contains("PEEK") {
                        // UID и флаги приходят и после письма
                        format!("* 1 FETCH (BODY[] {{{}}}\r\n{raw} UID {uid} FLAGS (\\Seen) INTERNALDATE \"{date}\")\r\n", raw.len())
                    } else {
                        format!("* 1 FETCH (UID {uid} INTERNALDATE \"{date}\")\r\n")
                    };
                }
            }
            if out.write_all(format!("{reply}{tag} OK done\r\n").as_bytes()).is_err() {
                return;
            }
        }
    }
}

/// Любое время в виде INTERNALDATE по Гринвичу.
fn internal_date(unix: i64) -> String {
    let text = codecatcher::util::mail_date(unix); // Sun, 21 Dec 2026 10:00:00 +0300
    let words: Vec<&str> = text.split(' ').collect();
    format!("{}-{}-{} {} {}", words[1], words[2], words[3], words[4], words[5])
}

fn server(capabilities: &'static str) -> Arc<Server> {
    Arc::new(Server { capabilities, ..Default::default() })
}

fn found(mailbox: &mut Mailbox) -> Vec<(String, bool)> {
    mailbox.poll(&Default::default()).unwrap().into_iter().filter(|f| !f.code.is_empty()).map(|f| (f.code, f.fresh)).collect()
}

#[test]
fn new_letters_are_found_once() {
    let server = server("");
    server.put("INBOX", 1, "111222", 3600); // старое: не показываем
    server.put("INBOX", 2, "333444", 600); // история: без окошка
    let mut mailbox = Mailbox::new("a@gmail.com", Secret::Password("x".into()), "h");
    mailbox.conn = Some(server.connect().unwrap());
    mailbox.folders = vec!["INBOX".into(), "Spam".into()];

    assert_eq!(found(&mut mailbox), [("333444".to_string(), false)]);
    assert_eq!(found(&mut mailbox), []);
    server.put("INBOX", 3, "555666", 0);
    server.put("Spam", 7, "777888", 0);
    mailbox.junk_at = None; // спам смотрим реже входящих
    assert_eq!(found(&mut mailbox), [("555666".to_string(), true), ("777888".to_string(), true)]);
    assert_eq!(found(&mut mailbox), []);
    let log = server.log.lock().unwrap();
    assert!(!log.iter().any(|c| c.starts_with("SELECT")), "ящик должен открываться только на чтение");
    assert_eq!(log[0], r#"LOGIN "me@a.com" "p\"w""#);
}

#[test]
fn query_goes_as_literal() {
    let server = server("");
    server.put("INBOX", 3, "1", 0);
    server.put("INBOX", 7, "1", 0);
    let other = server.clone();
    let browser = Browser::new(move || other.connect());
    assert_eq!(browser.search("INBOX", "счёт\" OR ALL", "").unwrap(), [7, 3]);
    assert_eq!(server.log.lock().unwrap().last().unwrap(), "UID SEARCH CHARSET UTF-8 TEXT {16} счёт\" OR ALL");
}

#[test]
fn list_survives_lost_connection() {
    let server = server("");
    server.put("INBOX", 5, "654321", 0);
    server.put("INBOX", 6, "123987", 0);
    *server.drop_on.lock().unwrap() = Some("FETCH");
    let other = server.clone();
    let browser = Browser::new(move || other.connect());
    let rows = browser.headers("INBOX", &[6, 5]).unwrap();
    assert_eq!(rows.iter().map(|r| r["uid"].as_u64().unwrap()).collect::<Vec<_>>(), [6, 5]);
    assert_eq!((&rows[0]["sender"], &rows[0]["address"], &rows[0]["seen"]), (&json!("Shop"), &json!("a@b.com"), &json!(true)));
    assert_eq!(rows[0]["code"], Value::Null);
}

#[test]
fn moving_never_deletes_other_letters() {
    for (capabilities, expected) in [
        ("MOVE UIDPLUS", vec!["UID MOVE 5,6 \"Bin 1\""]),
        ("UIDPLUS", vec!["UID COPY 5,6 \"Bin 1\"", "UID STORE 5,6 +FLAGS.SILENT (\\Deleted)", "UID EXPUNGE 5,6"]),
    ] {
        let server = server(capabilities);
        let other = server.clone();
        Browser::new(move || other.connect()).move_to("INBOX", &[5, 6], "trash").unwrap();
        let log = server.log.lock().unwrap();
        assert_eq!(log[log.len() - expected.len()..], expected);
    }
    let old = server("");
    let result = Browser::new(move || old.connect()).move_to("INBOX", &[5], "trash");
    assert_eq!(result, Err(Error::text("сервер не умеет перемещать письма")));
}

#[test]
fn quiet_server_does_not_hold_us() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(30))).unwrap();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(socket.try_clone().unwrap()).lines();
        socket.write_all(b"* OK hi\r\n").unwrap();
        while let Some(Ok(line)) = lines.next() {
            let tag = line.split(' ').next().unwrap().to_string();
            if line.ends_with("LOGOUT") {
                break;
            } else if line.ends_with("IDLE") {
                socket.write_all(b"+ idling\r\n").unwrap();
                assert_eq!(lines.next().unwrap().unwrap(), "DONE");
            } else {
                socket.write_all(b"* CAPABILITY IMAP4rev1 IDLE\r\n").unwrap();
            }
            socket.write_all(format!("{tag} OK done\r\n").as_bytes()).unwrap();
        }
    });
    let mut imap = Imap::over(Box::new(stream)).unwrap();
    imap.login("a", &Secret::Password("b".into())).unwrap();
    let start = std::time::Instant::now();
    assert!(!imap.idle(std::time::Duration::from_secs(1), || false).unwrap());
    assert!(start.elapsed().as_secs() < 5, "ожидание сервера длилось {:?}", start.elapsed());
}
