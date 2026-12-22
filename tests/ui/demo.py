"""Снимки окна для README и ролика на выдуманной почте: python tests/ui/demo.py программа.exe en|ru папка_для_снимков"""
import base64
import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

ME, WORK = "me@example.com", "work@example.com"
WORDS = {
    "en": {
        "code": ("Nova Bank", "Your sign-in code", "Hello!<br><br>Your sign-in code is <b>481 516</b>.<br>It is valid for 10 minutes. Never share it with anyone.<br><br>Nova Bank"),
        "codes": [("Pixel Games", "Confirm your login", "Your code: K7QF-2MXA. It is valid for 15 minutes."), ("Cloudbox", "Verification code", "Your verification code is 730114")],
        "talk": ("Anna", "Friday meeting", "Hi! Shall we meet on Friday at three?", "Three works for me. I will bring the drafts.", "Great. The new layout is attached, take a look before Friday."),
        "fraud": ("Steam Support", "Your account is locked", "We noticed a suspicious login. Sign in within 24 hours or your account will be deleted."),
        "plain": [("Accounting", "December invoice", "The invoice for December is attached.", 7000), ("Bookshop", "Your order is ready", "Your order is waiting at the pick-up point until Sunday.", 90000),
                  ("Max", "Weekend plans", "Hiking on Saturday? The forecast looks good.", 180000), ("City Clinic", "Appointment reminder", "You have an appointment on Tuesday at 10:30.", 260000)],
        "news": ["Super Sale", "Daily Coupons", "Travel Deals", "Gadget Weekly", "Fashion Now"], "offer": "Only today: 70% off everything!",
        "file": "layout.pdf", "names": ("Personal", "Work"),
    },
    "ru": {
        "code": ("Нова Банк", "Код для входа", "Здравствуйте!<br><br>Ваш код для входа: <b>481 516</b>.<br>Он действует 10 минут. Никому его не сообщайте.<br><br>Нова Банк"),
        "codes": [("Pixel Games", "Подтвердите вход", "Ваш код: K7QF-2MXA. Он действует 15 минут."), ("Cloudbox", "Код подтверждения", "Ваш код подтверждения 730114")],
        "talk": ("Аня", "Встреча в пятницу", "Привет! Встретимся в пятницу в три?", "Да, в три удобно. Захвачу наброски.", "Отлично. Новый макет во вложении, посмотри до пятницы."),
        "fraud": ("Steam Support", "Ваш аккаунт заблокирован", "Мы заметили подозрительный вход. Войдите в течение 24 часов, иначе аккаунт будет удалён."),
        "plain": [("Бухгалтерия", "Счёт за декабрь", "Счёт за декабрь во вложении.", 7000), ("Книжный", "Заказ готов", "Заказ ждёт вас в пункте выдачи до воскресенья.", 90000),
                  ("Максим", "Планы на выходные", "В субботу в горы? Погоду обещают хорошую.", 180000), ("Клиника", "Напоминание о приёме", "Вы записаны на вторник, 10:30.", 260000)],
        "news": ["Суперскидки", "Купоны дня", "Горящие туры", "Мир гаджетов", "Модный дом"], "offer": "Только сегодня: скидка 70% на всё!",
        "file": "макет.pdf", "names": ("Личная", "Работа"),
    },
}
THEMES = ["mono", "paper", "ocean", "sakura", "matrix", "coffee", "violet", "mint"]


def fill_with(w):
    import fake_mail as mail
    for user in (ME, WORK):
        mail.add_user(user)
    mail.FOLDERS.pop("&BCAEMAQxBD4EQgQw-")
    pdf = "Content-Type: application/pdf\r\nContent-Disposition: attachment; filename*=UTF-8''" + urllib.request.quote(w["file"]) \
        + "\r\nContent-Transfer-Encoding: base64\r\n\r\n" + base64.b64encode(b"%PDF-1.4 " + b"0" * 240000).decode()
    seen = ["\\Seen"]
    for n in range(27):
        sender = w["news"][n * n % 5]
        slug = f"news{w['news'].index(sender)}@example.com"
        mail.put(ME, "INBOX", mail.mime(sender, f"{w['offer']} №{n + 1}", w["offer"], address=slug, to=ME, extra="List-Unsubscribe: <mailto:stop@example.com>\r\n"),
                 age=(n + 5) * 86400, flags=seen)
    for sender, subject, body, age in reversed(w["plain"]):
        mail.put(ME, "INBOX", mail.mime(sender, subject, body, address=f"p{age}@example.com", to=ME), age=age, flags=seen if age > 80000 else [])
    name, subject, first, second, third = w["talk"]
    link = "In-Reply-To: <t1@example.com>\r\nReferences: <t1@example.com>\r\n"
    mail.put(ME, "INBOX", mail.mime(name, subject, first, ident="t1", address="anna@example.com", to=ME), age=30000, flags=seen)
    mail.put(ME, "Sent", mail.mime(w["names"][0], "Re: " + subject, second, ident="t2", address=ME, to="anna@example.com", extra=link), age=20000, flags=seen)
    mail.put(ME, "INBOX", mail.mime(name, "Re: " + subject, third, ident="t3", address="anna@example.com", to=ME, extra=link, parts=[pdf]), age=2400)
    mail.put(ME, "INBOX", mail.mime(*w["fraud"], address="help@stearn-login.example", to=ME), age=1500)
    for n, (sender, subject, body) in enumerate(w["codes"]):
        mail.put((WORK, ME)[n], "INBOX", mail.mime(sender, subject, body, address=f"code{n}@example.com", to=(WORK, ME)[n]), age=(140, 420)[n])
    sender, subject, body = w["code"]
    mail.put(ME, "INBOX", mail.mime(sender, subject, body, "html", address="security@example.com", to=ME), age=8)


def main(exe, lang, out):
    from playwright.sync_api import sync_playwright
    root = Path(tempfile.mkdtemp(prefix="codecatcher-demo-"))
    data = root / "data"
    data.mkdir()
    (data / "settings.json").write_text(json.dumps({
        "language": lang, "auto_copy": False, "sound": False, "autostart": False, "onboarded": True, "offline": False, "interval": 1, "hotkey": "Ctrl+Alt+F11",
        "ask_me": False, "popup": False, "popup_seconds": 3}), "utf-8")
    out.mkdir(parents=True, exist_ok=True)
    server = subprocess.Popen([sys.executable, __file__, "--serve", lang, str(root)], stdout=subprocess.PIPE)
    env = dict(os.environ, CODECATCHER_DATA=str(data), CODECATCHER_CA=str(root / "ca.pem"), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=9222")
    app = None
    try:
        assert server.stdout.readline().strip() == b"ready", "порты 993, 465 и 8025 должны быть свободны"
        app = subprocess.Popen([str(Path(exe).resolve())], env=env)
        with sync_playwright() as play:
            page = None
            for _ in range(80):
                try:
                    pages = play.chromium.connect_over_cdp("http://127.0.0.1:9222").contexts[0].pages
                    page = next((p for p in pages if "app.localhost" in p.url), None)
                except Exception:  # noqa: BLE001  окно ещё открывается
                    pass
                if page:
                    break
                time.sleep(0.25)
            page.set_default_timeout(8000)
            page.wait_for_function("state.settings !== null")
            page.context.new_cdp_session(page).send("Emulation.setDeviceMetricsOverride", {"width": 1160, "height": 725, "deviceScaleFactor": 2, "mobile": False})
            tab = lambda name: page.click(f"nav [data-tab={name}]")

            def shot(name):
                page.evaluate("$('toast').hidden = true; document.activeElement.blur()")
                time.sleep(0.4)
                page.screenshot(path=out / f"{name}.png")

            tab("boxes")
            for address, name, color in zip((ME, WORK), WORDS[lang]["names"], ("#4f7cff", "#2f9e6e")):
                page.fill("#address", address)
                page.fill("#password", "test pass")
                page.fill("#host", "localhost")
                page.click("#addButton")
                page.wait_for_function("(a) => state.accounts.some((x) => x.address === a)", arg=address)
                page.evaluate("([a, n, c]) => Promise.all([api().account_set(a, 'name', n), api().account_set(a, 'color', c)])", [address, name, color])
            page.wait_for_function("state.accounts.length === 2 && state.codes.length >= 3", timeout=20000)
            page.wait_for_function("document.querySelectorAll('#accounts .dot.on').length === 2")
            shot("boxes")
            tab("codes")
            shot("codes")
            tab("mail")
            page.click("#pickerButton")
            page.click("#pickerList .option >> nth=0")
            rows = page.locator("#rows .letter")
            rows.nth(4).wait_for()
            opened = "(s) => opened && opened.message && $('readSubject').textContent.includes(s)"
            for name, subject in (("letter", WORDS[lang]["code"][1]), ("fraud", WORDS[lang]["fraud"][1]), ("thread", WORDS[lang]["talk"][1])):
                rows.filter(has_text=subject).first.click()
                page.wait_for_function(opened, arg=subject)
                time.sleep(0.6)
                shot(name)
            for theme in THEMES:
                page.evaluate("(id) => { const x = THEMES.find((t) => t.id === id); return save({ theme: id, colors: x.colors }); }", theme)
                shot(f"theme_{theme}")
            page.evaluate("save({ theme: 'mono', colors: THEMES[0].colors })")
            tab("clean")
            page.click("#cleanLoad")
            page.locator("#cleanList > *").nth(4).wait_for()
            shot("clean")
            tab("look")
            shot("look")
            tab("settings")
            shot("settings")
            page.evaluate("$('quit').click()")
            app.wait(10)
    finally:
        if app and app.poll() is None:
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(app.pid)], capture_output=True)
        server.kill()


if __name__ == "__main__":
    if sys.argv[1] == "--serve":
        import fake_mail
        fake_mail.fill = lambda: fill_with(WORDS[sys.argv[2]])
        fake_mail.serve(Path(sys.argv[3]))
    else:
        main(sys.argv[1], sys.argv[2], Path(sys.argv[3]))
