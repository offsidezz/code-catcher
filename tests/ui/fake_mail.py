"""Поддельная почта для проверок: IMAP (993), SMTP (465), вход Microsoft и DeepL (8025). Только на этом компьютере.

python tests/ui/fake_mail.py ПАПКА   -> сертификат ПАПКА/ca.pem, журнал ПАПКА/server.log
Команды на 8025: POST /put {"user","folder","code"|"raw","age"}, GET /mail, GET /log, POST /drop (оборвать все связи)
"""

import base64
import datetime
import ipaddress
import itertools
import json
import re
import socket
import socketserver
import ssl
import sys
import threading
import time
from email.header import Header
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

PASSWORD = "testpass"
lock = threading.RLock()
numbers = itertools.count(1)
log: list[dict] = []
boxes: dict[str, dict[str, dict]] = {}
sent: list[dict] = []
live: set = set()
approve_after = [2]  # сколько раз ответить «ещё не подтвердили»
FOLDERS = {
    "INBOX": "", "Sent": "\\Sent", "Drafts": "\\Drafts", "Spam": "\\Junk", "Trash": "\\Trash",
    "&BCAEMAQxBD4EQgQw-": "",  # «Работа»
}


def note(kind, text):
    with lock:
        log.append({"t": time.time(), "kind": kind, "text": text})


def mime(sender, subject, body, kind="plain", extra="", parts=(), address=None, to="me@test.local", ident=None):
    address = address or ("news" if "list" in extra.lower() else "info") + "@example.com"
    head = (f"From: {Header(sender, 'utf-8').encode()} <{address}>\r\n"
            f"To: {to}\r\nSubject: {Header(subject, 'utf-8').encode()}\r\nMessage-ID: <{ident or f'letter{next(numbers)}'}@example.com>\r\n"
            f"MIME-Version: 1.0\r\n{extra}")
    text = f"Content-Type: text/{kind}; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n" + \
        base64.encodebytes(body.encode()).decode().replace("\n", "\r\n")
    if not parts:
        return (head + text).encode()
    return (head + 'Content-Type: multipart/mixed; boundary="BB"\r\n\r\n--BB\r\n' + text
            + "".join(f"--BB\r\n{p}\r\n" for p in parts) + "--BB--\r\n").encode()


def put(user, folder, raw, age=0, flags=()):
    with lock:
        box = boxes[user][folder]
        box["next"] += 1
        box["mail"][box["next"]] = {"raw": raw, "time": time.time() - age, "flags": set(flags)}


def add_user(user):
    boxes[user] = {f: {"next": 0, "mail": {}} for f in FOLDERS}


def fill():
    for user in ("one@test.local", "two@test.local"):
        add_user(user)
    one = "one@test.local"
    for n in range(25):
        put(one, "INBOX", mime(f"Магазин {n}", f"Заказ оформлен, письмо {n}", f"Здравствуйте! Это письмо номер {n}."),
            age=(30 - n) * 86400, flags=["\\Seen"] if n % 2 else [])
    put(one, "INBOX", mime("Newsletter", "Weekly digest", "<h1>Hello</h1><p>This is the weekly digest for you and your team. "
        'Please read <a href="https://example.com/more">more on the site</a>.</p>'
        '<img src="cid:pic1"><img src="http://127.0.0.1:8025/pixel.gif" width="1" height="1">'
        '<script>top.document.title="взлом"</script><img src="http://127.0.0.1:8025/big.gif" width="50" height="50">'
        '<img src="http://app.localhost/api/quit_app">', "html",
        "List-Unsubscribe: <https://127.0.0.1:8026/unsub>, <mailto:stop@example.com?subject=stop>\r\n"
        "List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n",
        parts=["Content-Type: image/gif\r\nContent-ID: <pic1>\r\nContent-Transfer-Encoding: base64\r\n\r\n"
               "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7"]), age=7200)
    put(one, "INBOX", mime("Бухгалтерия", "Счёт за декабрь", "Во вложении счёт.", parts=[
        "Content-Type: text/plain; charset=windows-1251\r\nContent-Transfer-Encoding: base64\r\n"
        "Content-Disposition: attachment; filename*=UTF-8''%D1%81%D1%87%D1%91%D1%82%20%E2%84%961.txt\r\n\r\n"
        + base64.b64encode("Сумма".encode("cp1251")).decode()]), age=3600)
    put(one, "INBOX", mime("Рассылка", "Mail list", "Hello", extra="List-Unsubscribe: <mailto:stop@example.com?subject=stop%20it>\r\n"), age=1800)
    put(one, "INBOX", mime("Банк", "Код подтверждения", "Ваш код: 481516"), age=600)
    put(one, "INBOX", mime("Аня", "Встреча в пятницу", "Давайте в три часа.", ident="talk1", address="anya@example.com",
        to="one@test.local, petya@example.com"), age=5 * 86400)
    put(one, "INBOX", mime("Аня", "Re: Встреча в пятницу", "Can we meet at four? Please bring the documents for the new project.", ident="talk2",
        address="anya@example.com", to="one@test.local, petya@example.com", extra="In-Reply-To: <talk1@example.com>\r\nReferences: <talk1@example.com>\r\n"), age=4 * 86400)
    put(one, "INBOX", mime("Steam Support", "Ваш аккаунт заблокирован", "Срочно войдите по ссылке. " * 40, address="help@stearn-login.ru"), age=3 * 86400)
    put(one, "INBOX", mime("Фотограф", "Снимки и договор", "Смотрите вложения.", parts=[
        "Content-Type: image/gif; name=photo.gif\r\nContent-Disposition: attachment; filename=photo.gif\r\nContent-Transfer-Encoding: base64\r\n\r\n"
        "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7",
        "Content-Type: application/pdf; name=doc.pdf\r\nContent-Disposition: attachment; filename=doc.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\n"
        + base64.b64encode(b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj 2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj "
                           b"3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>endobj trailer<</Root 1 0 R>>").decode()]), age=2 * 86400)
    put(one, "Spam", mime("Спамер", "You won", '<p>You won the prize</p><img src="http://127.0.0.1:8025/spam.gif" width="50" height="50">', "html"), age=5000)
    put(one, "&BCAEMAQxBD4EQgQw-", mime("Коллега", "Отчёт по особому проекту", "Слово ананас спрятано внутри"), age=9000)
    put("two@test.local", "INBOX", mime("Друг", "Привет из второго ящика", "Как дела?"), age=5400)


class Imap(socketserver.StreamRequestHandler):
    def setup(self):
        self.request = self.server.tls.wrap_socket(self.request, server_side=True)
        super().setup()

    def say(self, text):
        self.wfile.write(text if isinstance(text, bytes) else (text + "\r\n").encode())

    def handle(self):
        live.add(self.request)
        try:
            self.say("* OK [CAPABILITY IMAP4rev1 AUTH=XOAUTH2] fake")
            self.user = self.folder = None
            while line := self.rfile.readline():
                line = line.decode().rstrip("\r\n")
                literal = None
                if size := re.search(r"\{(\d+)\}$", line):
                    self.say("+ go")
                    literal = self.rfile.read(int(size[1]))
                    self.rfile.readline()
                    line = line[:size.start()].rstrip()
                tag, _, command = line.partition(" ")
                note("imap", re.sub(r"(LOGIN \S+) .*", r"\1 ***", command) + (f" <{literal[:80]!r}>" if literal else ""))
                if command == "IDLE":
                    self.idle(tag)
                    continue
                with lock:
                    status = self.run(command, literal)
                self.say(f"{tag} {status or 'OK done'}")
                if command == "LOGOUT":
                    break
        except OSError:
            pass
        finally:
            live.discard(self.request)

    def idle(self, tag):
        self.say("+ idling")
        known, done = len(self.mail), threading.Event()

        def news():
            nonlocal known
            while not done.wait(0.05):
                if len(self.mail) != known:
                    known = len(self.mail)
                    self.say(f"* {known} EXISTS")
        watcher = threading.Thread(target=news, daemon=True)
        watcher.start()
        self.rfile.readline()  # DONE
        done.set()
        watcher.join()
        self.say(f"{tag} OK done")

    def run(self, command, literal):
        word, _, rest = command.partition(" ")
        unquote = lambda s: s.strip().removeprefix('"').removesuffix('"')
        if word == "LOGIN":
            user, password = (unquote(x) for x in rest.split(" ", 1))
            if user not in boxes or password != PASSWORD:
                return "NO [AUTHENTICATIONFAILED] wrong"
            self.user = user
        elif word == "AUTHENTICATE":
            self.say("+ ")
            auth = base64.b64decode(self.rfile.readline()).decode()
            user, token = re.fullmatch("user=(.*)\x01auth=Bearer (.*)\x01\x01", auth).groups()
            note("oauth", token)
            if not token.startswith("access"):
                self.say("+ e30=")
                self.rfile.readline()
                return "NO bad token"
            if user not in boxes:
                add_user(user)
                put(user, "INBOX", mime("Microsoft", "Добро пожаловать", "Почта Outlook"), age=4000)
            self.user = user
        elif word == "CAPABILITY":
            self.say("* CAPABILITY IMAP4rev1 MOVE UIDPLUS IDLE AUTH=XOAUTH2")
        elif word == "LIST":
            for name, flag in FOLDERS.items():
                self.say(f'* LIST (\\HasNoChildren {flag}) "/" "{name}"')
        elif word in ("SELECT", "EXAMINE"):
            self.folder, self.readonly = unquote(rest), word == "EXAMINE"
            if self.folder not in boxes[self.user]:
                return "NO no such folder"
            self.say(f"* {len(self.mail)} EXISTS")
        elif word == "APPEND":
            put(self.user, unquote(rest.split(" (")[0]), literal, flags=["\\Seen"])
        elif word == "UID":
            return self.uid(rest, literal)

    @property
    def mail(self):
        return boxes[self.user][self.folder]["mail"]

    def uid(self, rest, literal):
        word, _, rest = rest.partition(" ")
        if word == "SEARCH":
            words = re.findall(r'"(?:[^"\\]|\\.)*"|\S+', re.sub(r"^CHARSET \S+ ", "", rest))
            words = [re.sub(r"\\(.)", r"\1", w[1:-1]) if w[0] == '"' else w for w in words]
            tests = []
            while words:
                tests.append(self.test(words, literal))
            uids = [u for u in sorted(self.mail) if all(t(u) for t in tests)]
            self.say("* SEARCH" + "".join(f" {u}" for u in uids))
            return
        ids, _, what = rest.partition(" ")
        uids = [int(u) for u in ids.split(",") if int(u) in self.mail]
        if word == "FETCH":
            for uid in uids:
                m = self.mail[uid]
                raw = m["raw"]
                if "HEADER" in what:
                    raw = raw.split(b"\r\n\r\n")[0] + b"\r\n\r\n"
                date = time.strftime("%d-%b-%Y %H:%M:%S +0000", time.gmtime(m["time"]))
                meta = f'UID {uid} FLAGS ({" ".join(sorted(m["flags"]))}) INTERNALDATE "{date}"'
                if "BODY" in what:
                    self.say(f"* {uid} FETCH ({meta} BODY[] {{{len(raw)}}}\r\n".encode() + raw + b")\r\n")
                else:
                    self.say(f"* {uid} FETCH ({meta} RFC822.SIZE {len(raw)})")
            return
        if self.readonly:
            return "NO read only"
        if word == "STORE":
            flags = set(re.search(r"\(([^)]*)\)", what)[1].split())
            for uid in uids:
                self.mail[uid]["flags"] = self.mail[uid]["flags"] | flags if what.startswith("+") else self.mail[uid]["flags"] - flags
        elif word == "MOVE":
            for uid in uids:
                m = self.mail.pop(uid)
                put(self.user, what.strip('"'), m["raw"], time.time() - m["time"], m["flags"])
        else:
            return "BAD unknown"

    def test(self, words, literal):
        import email
        word = words.pop(0)
        if word == "ALL":
            return lambda u: True
        if word == "UNSEEN":
            return lambda u: "\\Seen" not in self.mail[u]["flags"]
        if word == "SINCE":
            since = datetime.datetime.strptime(words.pop(0), "%d-%b-%Y").timestamp()
            return lambda u: self.mail[u]["time"] >= since
        if word == "UID":
            first = int(words.pop(0).split(":")[0])
            return lambda u: u >= first or u == max(self.mail)
        if word == "TEXT":
            return lambda u: literal.decode().lower() in self.plain(self.mail[u]["raw"]).lower()
        if word == "HEADER":
            name, value = words.pop(0), words.pop(0)
            return lambda u: value.lower() in (email.message_from_bytes(self.mail[u]["raw"]).get(name) or "\0").lower()
        if word == "OR":
            one, two = self.test(words, literal), self.test(words, literal)
            return lambda u: one(u) or two(u)
        raise ValueError(word)

    @staticmethod
    def plain(raw):
        import email
        m = email.message_from_bytes(raw)
        return " ".join((p.get_payload(decode=True) or b"").decode("utf-8", "replace") for p in m.walk())


class Smtp(socketserver.StreamRequestHandler):
    def setup(self):
        self.request = self.server.tls.wrap_socket(self.request, server_side=True)
        super().setup()

    def handle(self):
        say = lambda text: self.wfile.write((text + "\r\n").encode())
        say("220 fake")
        letter = {"to": []}
        while line := self.rfile.readline().decode().rstrip("\r\n"):
            word = line.upper()
            if word.startswith("EHLO"):
                say("250-fake\r\n250 AUTH PLAIN LOGIN XOAUTH2")
            elif word.startswith("AUTH PLAIN"):
                parts = line.split(" ")
                if len(parts) < 3:
                    say("334 ")
                    parts.append(self.rfile.readline().decode())
                _, user, password = base64.b64decode(parts[2]).decode().split("\0")
                say("235 ok" if user in boxes and password == PASSWORD else "535 no")
            elif word.startswith("MAIL"):
                letter["from"] = line
                say("250 ok")
            elif word.startswith("RCPT"):
                if "nobody@" in line:
                    say("550 no such user")
                else:
                    letter["to"].append(line)
                    say("250 ok")
            elif word == "DATA":
                say("354 go")
                body = b""
                while (part := self.rfile.readline()) != b".\r\n":
                    body += part[1:] if part.startswith(b"..") else part
                sent.append({**letter, "raw": body.decode()})
                note("smtp", "message")
                say("250 ok")
            elif word == "QUIT":
                say("221 bye")
                return
            else:
                say("250 ok")


class Web(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, body, status=200, kind="application/json"):
        data = body if isinstance(body, bytes) else json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/log":
            return self.reply(log)
        if self.path == "/mail":
            with lock:
                return self.reply({"sent": sent, "boxes": {u: {f: {str(i): sorted(m["flags"]) for i, m in b["mail"].items()}
                                                              for f, b in fs.items()} for u, fs in boxes.items()}})
        if self.path.startswith("/deepl/usage"):
            good = "good-key" in self.headers.get("Authorization", "")
            return self.reply({"character_count": 12, "character_limit": 500000} if good else {}, 200 if good else 403)
        if self.path == "/update":
            return self.reply({"tag_name": "v99.0.0", "html_url": "https://example.com/release", "assets": []})
        note("web", self.path)
        self.reply(base64.b64decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7"), kind="image/gif")

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0))).decode()
        if self.path == "/put":
            m = json.loads(body)
            raw = m["raw"].encode() if "raw" in m else mime(m.get("sender", "Банк"), m.get("subject", "Код подтверждения"),
                                                           m.get("body") or f"Ваш код: {m['code']}", m.get("kind", "plain"), address=m.get("address"))
            put(m["user"], m.get("folder", "INBOX"), raw, m.get("age", 0))
            return self.reply({})
        if self.path == "/drop":
            for s in list(live):
                try:
                    s.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
            return self.reply({})
        if self.path in ("/ai", "/v1/chat/completions"):
            m = json.loads(body)
            note("ai", json.dumps({"model": m["model"], "key": self.headers.get("x-api-key") or self.headers.get("Authorization")}))
            if "good-key" not in str(dict(self.headers)):
                return self.reply({"error": {"message": "bad key"}}, 401)
            text = "Просят срочно войти по ссылке."
            return self.reply({"stop_reason": "end_turn", "content": [{"type": "text", "text": text}]} if self.path == "/ai"
                              else {"choices": [{"message": {"content": text}}]})
        if self.path == "/deepl/translate":
            m = json.loads(body)
            note("deepl", m["target_lang"])
            return self.reply({"translations": [{"text": "ПЕРЕВОД " + t} for t in m["text"]]})
        note("oauth", self.path)
        if self.path == "/oauth/devicecode":
            return self.reply({"user_code": "ABCD-1234", "device_code": "dev", "interval": 1, "expires_in": 60,
                               "verification_uri": "https://microsoft.com/devicelogin"})
        if "refresh_token=" in body and "grant_type=refresh_token" in body:
            return self.reply({"access_token": "access-2", "refresh_token": "refresh-2", "expires_in": "3600"})
        if approve_after[0]:
            approve_after[0] -= 1
            return self.reply({"error": "authorization_pending"}, 400)
        return self.reply({"access_token": "access-1", "refresh_token": "refresh-1", "expires_in": 3600})


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = False
    daemon_threads = True

    def handle_error(self, request, client_address):
        note("error", repr(sys.exc_info()[1]))


def certificate(folder: Path) -> ssl.SSLContext:
    from cryptography import x509
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import ec

    key = ec.generate_private_key(ec.SECP256R1())
    name = x509.Name([x509.NameAttribute(x509.NameOID.COMMON_NAME, "localhost")])
    day = datetime.timedelta(days=1)
    today = datetime.datetime.now(datetime.timezone.utc)
    cert = (x509.CertificateBuilder().subject_name(name).issuer_name(name).public_key(key.public_key())
            .serial_number(x509.random_serial_number()).not_valid_before(today - day).not_valid_after(today + day)
            .add_extension(x509.BasicConstraints(ca=True, path_length=None), critical=True)
            .add_extension(x509.SubjectAlternativeName([x509.DNSName("localhost"),
                                                        x509.IPAddress(ipaddress.ip_address("127.0.0.1"))]), critical=False)
            .sign(key, hashes.SHA256()))
    (folder / "ca.pem").write_bytes(cert.public_bytes(serialization.Encoding.PEM))
    (folder / "key.pem").write_bytes(key.private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(folder / "ca.pem", folder / "key.pem")
    return context


def serve(folder):
    folder.mkdir(parents=True, exist_ok=True)
    tls = certificate(folder)
    fill()
    for port, handler in ((993, Imap), (465, Smtp)):
        server = Server(("127.0.0.1", port), handler)
        server.tls = tls
        threading.Thread(target=server.serve_forever, daemon=True).start()
    web = ThreadingHTTPServer(("127.0.0.1", 8025), Web)
    print("ready", flush=True)
    web.serve_forever()


if __name__ == "__main__":
    serve(Path(sys.argv[1]))
