"""Проверка всех кнопок окна на поддельной почте.

cargo build --profile quick --features fake
python tests/ui/check.py target/quick/codecatcher.exe

Берёт отдельную папку данных, настоящих ящиков не касается. Нужны playwright, cryptography и pillow.
"""

import atexit
import ctypes
import json
import os
import subprocess
import sys
import tempfile
import time
import traceback
import urllib.request
from pathlib import Path

from playwright.sync_api import sync_playwright

exe = str(Path(sys.argv[1]).resolve())
root = Path(tempfile.mkdtemp(prefix="codecatcher-ui-"))
data = root / "data"
data.mkdir()
WEB = "http://127.0.0.1:8025"
passed, failed = [], []


def web(path, body=None):
    request = urllib.request.Request(WEB + path, json.dumps(body).encode() if body is not None else None)
    with urllib.request.urlopen(request, timeout=10) as response:
        return json.load(response)


def until(what, seconds=10):
    end = time.time() + seconds
    while time.time() < end:
        if value := what():
            return value
        time.sleep(0.05)
    raise AssertionError("не дождался")


def clipboard(text=None):
    """Прочитать или вернуть буфер обмена человека."""
    command = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard -Raw" if text is None else \
        "$t=[Console]::In.ReadToEnd(); if($t){Set-Clipboard $t}"
    done = subprocess.run(["powershell", "-NoProfile", "-Command", command], input=(text or "").encode(), capture_output=True)
    return done.stdout.decode("utf-8", "replace").rstrip("\r\n")


def picture(handle, name):
    """Снимок одного окна, даже если его что-то закрывает."""
    from PIL import Image
    user32, gdi = ctypes.windll.user32, ctypes.windll.gdi32
    for function in (user32.GetDC, gdi.CreateCompatibleDC, gdi.CreateCompatibleBitmap, gdi.SelectObject):
        function.restype = ctypes.c_void_p
    rect = (ctypes.c_long * 4)()
    user32.GetWindowRect(ctypes.c_void_p(handle), rect)
    width, height = rect[2] - rect[0], rect[3] - rect[1]
    screen = ctypes.c_void_p(user32.GetDC(None))
    memory = ctypes.c_void_p(gdi.CreateCompatibleDC(screen))
    bitmap = ctypes.c_void_p(gdi.CreateCompatibleBitmap(screen, width, height))
    gdi.SelectObject(memory, bitmap)
    user32.PrintWindow(ctypes.c_void_p(handle), memory, 2)
    head = (ctypes.c_int32 * 10)(40, width, -height, 1 | 32 << 16)
    pixels = ctypes.create_string_buffer(width * height * 4)
    gdi.GetDIBits(memory, bitmap, 0, height, pixels, head, 0)
    gdi.DeleteDC(memory), gdi.DeleteObject(bitmap), user32.ReleaseDC(None, screen)
    Image.frombuffer("RGB", (width, height), pixels.raw, "raw", "BGRX", 0, 1).save(root / name)
    return rect


def windows(title=None, cls=None):
    """Окно только проверяемой программы: рядом может работать настоящая."""
    user32, kernel32, found = ctypes.windll.user32, ctypes.windll.kernel32, []

    @ctypes.WINFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)
    def look(handle, _):
        handle, pid, text = ctypes.c_void_p(handle), ctypes.c_ulong(), ctypes.create_unicode_buffer(500)
        user32.GetClassNameW(handle, text, 500)
        if cls and text.value != cls:
            return 1
        user32.GetWindowTextW(handle, text, 500)
        if title and text.value != title:
            return 1
        user32.GetWindowThreadProcessId(handle, ctypes.byref(pid))
        process, size = ctypes.c_void_p(kernel32.OpenProcess(0x1000, 0, pid)), ctypes.c_ulong(500)
        kernel32.QueryFullProcessImageNameW(process, 0, text, ctypes.byref(size))
        kernel32.CloseHandle(process)
        if text.value.lower() == exe.lower():
            found.append(handle.value)
        return 1
    user32.EnumWindows(look, 0)
    return found[0] if found else None


def stop():
    """Всё своё закрыть и вернуть буфер обмена, даже если проверка упала."""
    if app.poll() is None:
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(app.pid)], capture_output=True)
    server.kill()
    clipboard(saved_clipboard)


server = subprocess.Popen([sys.executable, str(Path(__file__).with_name("fake_mail.py")), str(root)], stdout=subprocess.PIPE)
assert server.stdout.readline().strip() == b"ready", "порты 993, 465 и 8025 должны быть свободны"
env = dict(os.environ, CODECATCHER_DATA=str(data), CODECATCHER_CA=str(root / "ca.pem"),
           CODECATCHER_OAUTH=WEB + "/oauth", CODECATCHER_OAUTH_HOST="localhost", CODECATCHER_DEEPL=WEB + "/deepl",
           CODECATCHER_AI=WEB + "/ai", CODECATCHER_UPDATE=WEB + "/update",
           WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=9222")
settings = {"auto_copy": False, "sound": False, "ask_me": False, "interval": 1, "undo_seconds": 1, "language": "ru", "hotkey": "Ctrl+Alt+F11", "popup_seconds": 3, "popup_corner": "tl"}
(data / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
ctypes.windll.shcore.SetProcessDpiAwareness(2)
saved_clipboard = clipboard()
app = subprocess.Popen([exe], env=env)
atexit.register(stop)
play = sync_playwright().start()


def attach():
    def ready():
        try:
            return urllib.request.urlopen("http://127.0.0.1:9222/json", timeout=1).read().count(b"app.localhost")
        except OSError:
            return None
    until(ready, 20)


    def connect():
        try:
            browser = play.chromium.connect_over_cdp("http://127.0.0.1:9222")
        except Exception:  # noqa: BLE001  страница ещё загружается
            return None
        page = next((p for p in browser.contexts[0].pages if "app.localhost" in p.url), None)
        if not page:
            browser.close()  # только отключается, окно остаётся
        return page
    page = until(connect, 20)
    page.set_default_timeout(8000)
    page.on("pageerror", lambda e: failed.append(("ошибка в окне", str(e))))
    page.wait_for_function("state.settings !== null || !$('lock').hidden")
    return page


ONLY = [part for part in os.environ.get("CHECK_ONLY", "").split(",") if part]  # «код,вложения»: только эти проверки


def check(name):
    def run(work):
        if ONLY and not any(part in name for part in ["первая настройка", "ящик добавляется", "ящик из Python", *ONLY]):
            return
        try:
            work()
            passed.append(name)
            print("  ok ", name, flush=True)
        except Exception as error:  # noqa: BLE001
            failed.append((name, str(error)))
            print("ОШИБКА", name, "|", str(error)[:600], "|", traceback.extract_tb(error.__traceback__)[1].line, flush=True)
    return run


page = attach()
text = lambda selector: page.locator(selector).inner_text()
rows = page.locator("#rows .letter")


def read(name):
    """Файл на миг занят, пока программа его заменяет."""
    while True:
        try:
            return (data / name).read_text("utf-8")
        except PermissionError:
            time.sleep(0.02)


def setting(key):
    return json.loads(read("settings.json"))[key]


def says(selector, part, seconds=10):
    try:
        until(lambda: part in (page.locator(selector).text_content() or ""), seconds)
    except AssertionError:
        raise AssertionError(f"{selector}: ждал «{part}», а там «{page.locator(selector).text_content()}»") from None


def tab(name):
    page.click(f"nav [data-tab={name}]")


def open_letter(subject):
    rows.filter(has_text=subject).first.click()
    page.wait_for_function("(s) => opened && opened.message && $('readSubject').textContent.includes(s)", arg=subject)


def flags(user, folder="INBOX"):
    return web("/mail")["boxes"][user][folder]


def add(address, password, host="localhost"):
    page.fill("#address", address)
    page.fill("#password", password)
    page.fill("#host", host)
    page.click("#addButton")
    page.wait_for_function("!$('addButton').disabled")


@check("первая настройка: шаги, язык и основные функции")
def _():
    says("#welcome", "Шаг 1 из 4")
    page.click("#welcomeBody button:has-text('English')")
    page.wait_for_function("lang.code === 'en' && !$('welcome').hidden")
    says("#welcome", "Step 1 of 4")
    page.click("#welcomeBody button:has-text('Русский')")
    page.wait_for_function("lang.code === 'ru' && !$('welcome').hidden")
    page.screenshot(path=root / "welcome.png")
    page.click("#welcomeButtons .solid")
    page.uncheck("#welcomeBody .switch >> nth=2")
    page.click("#welcomeButtons .solid")
    page.click("#welcomeBody button:has-text('Gmail')")
    says("#welcomeGuide", "16 букв")
    page.click("#welcomeButtons .solid")
    says("#welcome", "Готово")
    page.click("#welcomeButtons .solid")
    until(lambda: setting("onboarded"))


@check("первый запуск открывает «Ящики»")
def _():
    assert page.locator("#boxes").is_visible()
    says("#providers", "Gmail")


@check("неверный пароль, опечатка и Outlook объясняются")
def _():
    tab("boxes")
    add("one@test.local", "bad")
    says("#message", "Почта не пустила")
    add("me@yadex.ru", "x", "")
    says("#message", "me@yandex.ru")
    add("me@outlook.com", "x", "")
    says("#message", "Войти через Microsoft")
    add("a@b.test", "x", "no-such-host.invalid")
    says("#message", "Сервер не найден")


@check("ящик добавляется, пароль зашифрован")
def _():
    add("one@test.local", "test pass")
    says("#message", "Ящик подключён")
    raw = read("accounts.json")
    assert "testpass" not in raw
    says("#accounts", "one@test.local")
    until(lambda: page.locator("#accounts .dot.on").count() == 1)


@check("ящик из Python-версии читается без ввода пароля")
def _():
    code = ("import sys; sys.path.insert(0, sys.argv[1]); from pathlib import Path; from core.mail import AccountStore;"
            "s = AccountStore(Path(sys.argv[2])); assert s.password(s.load()[0]) == 'testpass';"
            "s.add('two@test.local', 'testpass', 'localhost')")
    source = Path(__file__).resolve().parents[3] / "ловец_кодов"
    if not source.exists():
        return add("two@test.local", "testpass")
    subprocess.run([sys.executable, "-B", "-c", code, str(source), str(data / "accounts.json")], check=True)
    page.evaluate("api().set_settings({})")
    until(lambda: page.locator("#accounts .dot.on").count() == 2, 15)


@check("список, страницы и общие входящие")
def _():
    tab("mail")
    page.click("#pickerButton")
    page.click("#pickerList .option:has-text('one@test.local')")
    says("#listStatus", "10 из 33")
    assert "Код подтверждения" in rows.nth(0).inner_text(), rows.nth(0).inner_text()
    page.click("#more")
    says("#listStatus", "20 из 33")
    page.click("#pickerButton")
    page.click("#pickerList .option:has-text('Все ящики')")
    says("#listStatus", "10 из 34")
    subjects = rows.locator(".subject").all_inner_texts()
    assert "Привет из второго ящика" in subjects[3], subjects


@check("папки, своя папка по-русски, спам без картинок")
def _():
    page.click("#pickerButton")
    page.click("#pickerList .option:has-text('one@test.local')")
    until(lambda: setting("last_box") == "one@test.local")
    says("#folders", "Работа")
    page.click("#folders .folder:has-text('Работа')")
    says("#listStatus", "1 из 1")
    page.click("#folders .folder:has-text('Спам')")
    open_letter("You won")
    assert page.locator("#showImages").is_visible() and not page.locator("#unsubscribe").is_visible()
    time.sleep(0.5)
    assert not any("spam.gif" in r["text"] for r in web("/log"))
    page.click("#folders .folder:has-text('Входящие')")
    says("#listStatus", "10 из 33")


@check("поиск по всей почте и быстрый фильтр")
def _():
    page.fill("#search", "ананас")
    page.press("#search", "Enter")
    says("#rows", "Отчёт по особому проекту")
    page.fill("#search", 'нет" OR ALL')
    page.press("#search", "Enter")
    says("#listStatus", "Ничего не нашлось")
    page.fill("#search", "")
    says("#listStatus", "10 из 33")
    page.fill("#search", "банк")
    until(lambda: rows.count() == 1)
    page.fill("#search", "")


@check("письмо: HTML, вложенная картинка, без слежки и скриптов")
def _():
    open_letter("Weekly digest")
    frame = page.frame_locator("#body")
    frame.locator("h1").wait_for()
    until(lambda: any("big.gif" in r["text"] for r in web("/log")))
    log = [r["text"] for r in web("/log")]
    assert not any("pixel.gif" in r for r in log)
    assert "взлом" not in page.title()
    assert frame.locator("img").first.get_attribute("src").startswith("data:image/gif;base64,")
    assert app.poll() is None, "картинка из письма не должна управлять программой"
    uid = page.evaluate("String(opened.item.uid)")
    assert "\\Seen" in flags("one@test.local")[uid]


@check("ссылка открывается только после подтверждения")
def _():
    page.frame_locator("#body").locator("a").click()
    says("#linkText", "https://example.com/more")
    assert not (data / "opened.log").exists()
    page.click("#linkOpen")
    until(lambda: (data / "opened.log").exists() and "https://example.com/more" in (data / "opened.log").read_text("utf-8"))


@check("отписка в один шаг не ходит в локальную сеть")
def _():
    page.click("#unsubscribe")
    says("#linkText", "127.0.0.1")
    page.click("#linkOpen")
    says("#toast", "локальную сеть")


@check("отписка письмом подставляет адрес и тему")
def _():
    open_letter("Mail list")
    page.click("#unsubscribe")
    assert page.input_value("#composeTo") == "stop@example.com" and page.input_value("#composeSubject") == "stop it"
    page.click("#composeDelete")
    says("#undoText", "Черновик удалён")
    until(lambda: not page.locator("#undoBar").is_visible())


@check("вложение сохраняется с исходными байтами")
def _():
    open_letter("Счёт за декабрь")
    page.click("#files button")
    says("#toast", "Сохранено")
    page.click("#files button")
    until(lambda: len(list((data / "Downloads").glob("*"))) == 2)
    assert sorted(f.name for f in (data / "Downloads").iterdir()) == ["счёт №1 (1).txt", "счёт №1.txt"]
    assert (data / "Downloads" / "счёт №1.txt").read_bytes() == "Сумма".encode("cp1251")


@check("ответ уходит с цитатой и попадает в «Отправленные»")
def _():
    page.click("#reply")
    assert page.input_value("#composeSubject") == "Re: Счёт за декабрь"
    page.click("#composeSend")
    says("#composeStatus", "Напишите текст")
    page.fill("#composeText", "Спасибо!\n.точка")
    page.fill("#composeTo", "nobody@example.com")
    page.click("#composeSend")
    says("#composeStatus", "Сервер не принял адрес")
    page.fill("#composeTo", "Боб <bob@example.com>")
    page.click("#composeSend")
    page.click("#undo")
    assert page.locator("#compose").is_visible() and not web("/mail")["sent"], "«Отменить» должно вернуть письмо"
    page.click("#composeSend")
    says("#toast", "Письмо отправлено")
    until(lambda: page.evaluate("api().drafts()")["items"] == [])
    import email
    import email.policy
    mail = web("/mail")
    message = email.message_from_string(mail["sent"][-1]["raw"], policy=email.policy.default)
    body = message.get_content()
    assert message["Subject"] == "Re: Счёт за декабрь" and message["In-Reply-To"], message["Subject"]
    assert body.startswith("Спасибо!") and "\n.точка" in body and "> Во вложении счёт." in body, body
    until(lambda: len(flags("one@test.local", "Sent")) == 1)


@check("звёздочка, прочитано, выбор всех")
def _():
    page.keyboard.press("Escape")
    row = rows.filter(has_text="Mail list")
    uid = row.get_attribute("data-key").split("|")[2]
    row.locator(".star").click()
    until(lambda: "\\Flagged" in flags("one@test.local")[uid])
    row.locator(".check").check()
    page.click("[data-bulk=unread]")
    until(lambda: "\\Seen" not in flags("one@test.local")[uid])
    page.check("#selectAll")
    page.click("[data-bulk=read]")
    until(lambda: "\\Seen" in flags("one@test.local")[uid])


@check("«Выбрать все» не трогает письма, скрытые поиском")
def _():
    kept = len(flags("one@test.local"))
    trashed = len(flags("one@test.local", "Trash"))
    page.check("#selectAll")
    page.fill("#search", "письмо 24")
    until(lambda: rows.count() == 1)
    says("#bulkCount", "Выбрано: 1")
    page.uncheck("#selectAll")
    page.check("#selectAll")
    page.click("[data-bulk=trash]")
    page.fill("#search", "")
    until(lambda: len(flags("one@test.local", "Trash")) == trashed + 1)
    time.sleep(0.5)
    assert len(flags("one@test.local")) == kept - 1, "убралось лишнее"
    page.click("#folders .folder:has-text('Корзина')")
    rows.filter(has_text="письмо 24").locator(".check").check()
    page.click("[data-bulk=inbox]")
    until(lambda: len(flags("one@test.local")) == kept)
    page.click("#folders .folder:has-text('Входящие')")
    says("#listStatus", "10 из")


@check("список почт поверх панелей, Esc закрывает только его")
def _():
    rows.first.click()
    page.wait_for_function("opened && opened.message")
    page.click("#pickerButton")
    covered = page.evaluate("""() => [...document.querySelectorAll('#pickerList .option, #pickerList .bell')].filter((node) => {
        const box = node.getBoundingClientRect(); const top = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
        return !node.contains(top); }).length""")
    assert covered == 0, f"закрыто кнопок: {covered}"
    page.keyboard.press("Escape")
    assert not page.locator("#pickerList").is_visible() and page.evaluate("!!opened")
    page.keyboard.press("Escape")
    page.wait_for_function("!opened")


@check("письмо в тёмной теме: луна, свои цвета и простой текст читаются")
def _():
    open_letter("Weekly digest")
    until(lambda: page.evaluate("$('body').contentDocument.documentElement.classList.contains('dim')"))
    page.click("#dim")
    assert not page.evaluate("$('body').contentDocument.documentElement.classList.contains('dim')")
    open_letter("Счёт за декабрь")
    assert not page.locator("#dim").is_visible()
    until(lambda: page.evaluate("$('body').contentDocument.body.textContent.includes('Во вложении')"))
    from PIL import Image
    page.locator("#body").screenshot(path=root / "plain.png")
    assert max(Image.open(root / "plain.png").convert("L").getpixel((300, 200)), 0) < 90, "простое письмо должно быть на тёмном"
    page.keyboard.press("Escape")


@check("стрелки, Delete в корзину, Esc")
def _():
    page.focus("#rows .letter:nth-child(1)")
    page.keyboard.press("Enter")
    page.wait_for_function("opened && opened.message")
    first = text("#readSubject")
    page.keyboard.press("ArrowDown")
    page.wait_for_function("(s) => opened && opened.message && $('readSubject').textContent !== s", arg=first)
    before = len(flags("one@test.local"))
    page.keyboard.press("Delete")
    says("#undoText", "корзину")
    until(lambda: len(flags("one@test.local")) == before - 1 and len(flags("one@test.local", "Trash")) == 1)
    page.wait_for_function("opened && opened.message")
    page.keyboard.press("Escape")
    page.wait_for_function("!opened")


@check("в спам и обратно во входящие")
def _():
    open_letter("письмо 24")
    page.click("#toJunk")
    says("#undoText", "спам")
    until(lambda: len(flags("one@test.local", "Spam")) == 2)
    page.keyboard.press("Escape")
    page.click("#folders .folder:has-text('Спам')")
    says("#rows", "письмо 24")
    rows.filter(has_text="письмо 24").locator(".check").check()
    page.click("[data-bulk=inbox]")
    says("#undoText", "входящие")
    until(lambda: len(flags("one@test.local", "Spam")) == 1)
    page.click("#folders .folder:has-text('Входящие')")
    says("#rows", "письмо 24")


@check("обрыв связи чинится сам")
def _():
    web("/drop", {})
    page.click("#reload")
    says("#listStatus", "10 из 32")


@check("новый код: окошко, вкладка «Коды», автокопирование")
def _():
    tab("codes")
    web("/put", {"user": "two@test.local", "code": "730114"})
    says("#heroCode", "730114", 15)
    rect = picture(until(lambda: windows(cls="CodeCatcherPopup"), 3), "popup.png")
    assert rect[0] < 100 and rect[1] < 100, "угол из настроек"
    until(lambda: not windows(cls="CodeCatcherPopup"), 8)
    tab("settings")
    page.check("[data-key=auto_copy]")
    until(lambda: setting("auto_copy"))
    web("/put", {"user": "one@test.local", "folder": "Spam", "code": "918273"})
    tab("codes")
    says("#heroCode", "918273", 15)
    says("#list", "730114")
    until(lambda: clipboard() == "918273", 5)
    page.click("#list button")
    says("#toast", "730114")
    until(lambda: clipboard() == "730114", 5)
    page.click("#heroCopy")
    until(lambda: clipboard() == "918273", 5)


@check("режим по клавише: связи нет, проверка по кнопке")
def _():
    tab("settings")
    page.select_option("[data-key=mode]", "manual")
    until(lambda: setting("mode") == "manual")
    tab("boxes")
    says("#accounts", "Проверка по клавише")
    web("/put", {"user": "two@test.local", "code": "445566"})
    tab("codes")
    page.click("#checkNow")
    says("#heroCode", "445566", 15)
    tab("settings")
    page.select_option("[data-key=mode]", "auto")
    page.check("[data-key=paused]")
    until(lambda: setting("paused"))
    tab("boxes")
    says("#accounts", "Пауза")
    tab("settings")
    page.uncheck("[data-key=paused]")
    page.uncheck("[data-key=auto_copy]")
    until(lambda: not setting("auto_copy"))


@check("горячая клавиша меняется, занятая видна")
def _():
    user32 = ctypes.windll.user32
    assert user32.RegisterHotKey(None, 77, 3, 0x78)  # Ctrl+Alt+F9 занимаем сами
    page.focus("#hotkey")
    page.keyboard.press("Control+Alt+F9")
    until(lambda: setting("hotkey") == "Ctrl+Alt+F9")
    says("#hotkeyHint", "занято")
    user32.UnregisterHotKey(None, 77)
    page.focus("#hotkey")
    page.keyboard.press("Control+Alt+F10")
    until(lambda: setting("hotkey") == "Ctrl+Alt+F10")
    says("#hotkeyHint", "Проверить почту")
    assert not user32.RegisterHotKey(None, 78, 3, 0x79), "клавишу должна держать программа"


@check("настройки сохраняются, разделы и папки прячутся")
def _():
    page.fill("[data-key=interval]", "0.01")
    page.press("[data-key=interval]", "Tab")
    until(lambda: setting("interval") == 0.1)
    page.fill("[data-key=interval]", "2.5")
    page.press("[data-key=interval]", "Tab")
    until(lambda: setting("interval") == 2.5)
    page.check("[data-key=compact]")
    until(lambda: setting("compact"))
    page.click("[data-list=hidden_tabs] [data-value=look]")
    until(lambda: setting("hidden_tabs") == ["look"])
    until(lambda: not page.locator("nav [data-tab=look]").is_visible())
    page.click("[data-list=hidden_tabs] [data-value=look]")
    page.click("[data-list=hidden_folders] [data-value=junk]")
    until(lambda: setting("hidden_folders") == ["junk"])
    page.click("[data-list=hidden_folders] [data-value=junk]")
    until(lambda: setting("hidden_folders") == [])
    page.click("#testPopup")
    until(lambda: windows(cls="CodeCatcherPopup"), 3)


@check("поиск по настройкам и переход к разделу")
def _():
    page.fill("#setSearch", "звук, когда")
    until(lambda: page.locator("#settings .row:visible").count() == 1)
    page.fill("#setSearch", "")
    page.click(".setnav .folder:has-text('Программа')")
    until(lambda: page.evaluate("$('settings').scrollTop") > 500)
    assert page.locator(".setnav [aria-current=true]").inner_text() == "Программа"


@check("оформление: вид, тема, своя тема, код темы")
def _():
    tab("look")
    page.click("#designs button:has-text('Терминал')")
    page.click("#themes button:has-text('Матрица')")
    page.click("#backdrops button:has-text('Сетка')")
    until(lambda: setting("backdrop") == "grid")
    until(lambda: setting("theme") == "matrix" and setting("design") == "terminal")
    page.fill("#themeImport", "theme:#102030#203040#ffffff#ff8800")
    page.fill("#themeName", "Проба")
    page.click("#themeLoad")
    until(lambda: setting("colors")["bg"] == "#102030")
    page.click("#themeExport")
    until(lambda: clipboard().startswith("theme:#102030"), 5)
    page.click("#themes .remove")
    until(lambda: setting("custom_themes") == [])


@check("горячая клавиша, значок у часов")
def _():
    user32 = ctypes.windll.user32
    tray = windows(cls="CodeCatcherTray")
    web("/put", {"user": "one@test.local", "code": "556677"})
    user32.PostMessageW(tray, 0x312, 1, 0)
    until(lambda: clipboard() == "556677", 8)
    user32.PostMessageW(tray, 0x8001, 1, 0x205)  # правая кнопка
    until(lambda: windows(cls="#32768"), 3)
    user32.PostMessageW(tray, 0x1F, 0, 0)
    until(lambda: not windows(cls="#32768"), 3)


@check("картинки выключены: показать один раз и всегда от отправителя")
def _():
    tab("settings")
    page.locator("[data-key=show_images]").uncheck()
    until(lambda: not setting("show_images"))
    tab("mail")
    page.click("#folders .folder:has-text('Входящие')")
    open_letter("Weekly digest")
    seen = lambda: sum("big.gif" in r["text"] for r in web("/log"))
    before = seen()
    page.wait_for_selector("#showImages")
    time.sleep(0.5)
    assert seen() == before, "картинка загрузилась без спроса"
    page.click("#trustImages")
    until(lambda: seen() > before)
    assert setting("image_senders")
    page.screenshot(path=root / "window.png")


@check("ссылка «где взять пароль»")
def _():
    tab("boxes")
    page.click("#guideNames button:has-text('Gmail')")
    page.click("#guide button")
    until(lambda: "apppasswords" in (data / "opened.log").read_text("utf-8"))


@check("DeepL: ключ проверяется, хранится зашифрованным, переводит")
def _():
    tab("settings")
    page.fill("#deeplKey", "bad")
    page.click("#deeplForm button")
    says("#deeplStatus", "не принял ключ")
    page.fill("#deeplKey", "good-key:fx")
    page.click("#deeplForm button")
    says("#deeplStatus", "12 из 500000")
    assert "good-key" not in (data / "deepl.key").read_text()
    page.select_option("[data-key=translate_engine]", "deepl")
    until(lambda: setting("translate_engine") == "deepl")
    tab("mail")
    open_letter("Weekly digest")
    page.click("#translate")
    says("#langText", "Переведено через DeepL", 20)
    assert "ПЕРЕВОД" in page.frame_locator("#body").locator("h1").inner_text() + text("#readSubject")
    page.click("#translate")
    assert text("#readSubject") == "Weekly digest"


@check("перевод на компьютере: скачать модель и перевести")
def _():
    if "--no-download" in sys.argv:
        return
    tab("settings")
    page.select_option("[data-key=translate_engine]", "local")
    until(lambda: setting("translate_engine") == "local")
    tab("mail")
    page.click("#translate")
    says("#langText", "Нужно один раз скачать", 30)
    page.click("#langLoad")
    says("#langText", "Переведено на этом компьютере", 90)
    translated = page.frame_locator("#body").locator("h1").inner_text()
    print("       Hello ->", translated, "|", text("#readSubject"))
    assert any("а" <= c <= "я" for c in translated.lower())
    page.click("#langAlways")
    until(lambda: setting("auto_languages") == ["en"])
    tab("settings")
    says("#langSize", "МБ")
    page.click("#langClear")
    says("#langSize", "Пока ничего")


@check("вход Microsoft")
def _():
    tab("boxes")
    page.fill("#address", "me@outlook.test")
    page.click("#microsoft")
    says("#message", "Client ID")
    tab("settings")
    page.fill("[data-key=client_id]", "11111111-1111-1111-1111-111111111111")
    page.press("[data-key=client_id]", "Tab")
    until(lambda: setting("client_id"))
    tab("boxes")
    page.click("#microsoft")
    says("#msText", "ABCD-1234")
    says("#msText", "Ящик подключён", 15)
    until(lambda: any(r["text"] == "access-2" for r in web("/log")), 20)
    raw = read("accounts.json")
    assert "refresh" not in raw
    until(lambda: page.locator("#accounts .dot.on").count() == 3, 15)


@check("ловля кодов отключается, ящик удаляется")
def _():
    card = page.locator("#accounts .card", has_text="me@outlook.test")
    card.locator(".switch").uncheck()
    until(lambda: "Без уведомлений" in card.inner_text())
    card = page.locator("#accounts .card", has_text="me@outlook.test")
    page.evaluate("[...document.querySelectorAll('#accounts .card')].at(-1).querySelector('.cardactions').lastChild.click()")
    page.evaluate("[...document.querySelectorAll('#accounts .card')].at(-1).querySelector('.cardactions').lastChild.click()")
    until(lambda: "outlook.test" not in read("accounts.json"))


def window():
    return windows("Ловец кодов", "Window Class")


def close_window():
    ctypes.windll.user32.PostMessageW(window(), 0x10, 0, 0)


@check("мгновенный приём: код приходит быстрее секунды")
def _():
    tab("codes")
    time.sleep(1.5)  # все ящики успели встать на ожидание
    page.evaluate("api().set_settings({interval: 60})")
    time.sleep(2.5)
    assert any(r["text"] == "IDLE" for r in web("/log"))
    start = time.time()
    web("/put", {"user": "one@test.local", "code": "202122"})
    says("#heroCode", "202122", 6)
    print(f"       от письма до экрана {time.time() - start:.1f} с")
    page.evaluate("api().set_settings({interval: 1})")


@check("срок кода, «Это не код» и «Это код»")
def _():
    says("#heroLife", "Ещё 10 мин")
    web("/put", {"user": "one@test.local", "sender": "Склад", "address": "box@sklad.example", "subject": "Склад", "body": "Код: 303132"})
    says("#heroCode", "303132", 10)
    page.click("#heroWrong")
    until(lambda: setting("not_codes") == ["box@sklad.example"])
    says("#heroCode", "202122")
    web("/put", {"user": "one@test.local", "sender": "Клуб", "address": "in@club.example", "subject": "Пропуск", "body": "Ваше слово дня: zebra-77 сегодня"})
    tab("mail")
    page.click("#folders .folder:has-text('Входящие')")
    until(lambda: rows.filter(has_text="Пропуск").count() or page.click("#reload"), 10)
    open_letter("Пропуск")
    page.evaluate("""() => { const doc = $('body').contentDocument; const walk = doc.createTreeWalker(doc.body, 4); let n;
        while ((n = walk.nextNode())) { const at = n.data.indexOf('zebra-77'); if (at >= 0) { doc.getSelection().setBaseAndExtent(n, at, n, at + 8); break; } } }""")
    page.click("#selectCode")
    says("#noteText", "Запомнил")
    assert setting("learned")[0]["sender"] == "in@club.example"
    web("/put", {"user": "one@test.local", "sender": "Клуб", "address": "in@club.example", "subject": "Пропуск", "body": "Ваше слово дня: tiger-42 сегодня"})
    tab("codes")
    says("#heroCode", "tiger-42", 10)


@check("кнопка «Подтвердить вход» и чужой адрес сервиса")
def _():
    link = '<p>Нажмите</p><a href="https://login.example.com/ok?a=1">Подтвердить вход</a>'
    web("/put", {"user": "one@test.local", "sender": "Форум", "address": "noreply@example.com", "subject": "Подтвердите вход", "body": link, "kind": "html"})
    says("#heroCode", "login.example.com", 10)
    page.click("#heroCopy")
    until(lambda: "login.example.com/ok" in (data / "opened.log").read_text("utf-8"))
    web("/put", {"user": "one@test.local", "sender": "Steam", "address": "a@stearn.ru", "subject": "Steam code", "body": "Your code: 919293"})
    says("#askBar", "адрес чужой", 10)
    page.click("#askNo")
    says("#advice", "Смените пароль")
    page.click("#advice button")


@check("правила сервиса: не копировать, звук")
def _():
    tab("settings")
    page.check("[data-key=auto_copy]")
    page.fill("#serviceMatch", "игра")
    page.select_option("#serviceCopy", "no")
    page.select_option("#serviceSound", "none")
    page.click("#serviceForm button")
    until(lambda: setting("service_rules") and setting("auto_copy"))
    before = clipboard()
    web("/put", {"user": "one@test.local", "sender": "Игра", "address": "x@game.example", "code": "717273"})
    tab("codes")
    says("#heroCode", "717273", 10)
    time.sleep(0.5)
    assert clipboard() == before
    tab("settings")
    page.click("#serviceRules button")
    page.uncheck("[data-key=auto_copy]")
    until(lambda: not setting("service_rules") and not setting("auto_copy"))


@check("вставка кода клавишей")
def _():
    page.check("[data-key=paste_on]")
    page.focus("#pasteHotkey")
    page.keyboard.press("Control+Alt+F8")
    until(lambda: setting("paste_hotkey") == "Ctrl+Alt+F8")
    time.sleep(1)
    user32 = ctypes.windll.user32
    assert not user32.RegisterHotKey(None, 79, 3, 0x77), "клавишу вставки должна держать программа"
    page.uncheck("[data-key=paste_on]")
    until(lambda: not setting("paste_on"))


@check("код в письме подсвечен, даже если разбит пробелом")
def _():
    web("/put", {"user": "one@test.local", "subject": "Разбитый код", "body": "<p>Ваш код: <b>902 118</b></p>", "kind": "html"})
    tab("codes")
    says("#heroCode", "902118")
    tab("mail")
    page.click("#reload")
    open_letter("Разбитый код")
    until(lambda: page.frame_locator("#body").locator("mark").inner_text() == "902 118")


@check("цепочка писем, ответить всем, обман, суть")
def _():
    tab("mail")
    page.fill("#search", "Встреча")
    page.press("#search", "Enter")
    page.fill("#search", "Аня")
    page.press("#search", "Enter")
    page.fill("#search", "")
    page.select_option("#pageSize", "50")
    says("#listStatus", "из")
    until(lambda: rows.filter(has_text="Встреча в пятницу").count() == 1)
    assert "2" in rows.filter(has_text="Встреча в пятницу").locator(".count").first.inner_text()
    open_letter("Встреча в пятницу")
    says("#thread", "писем: 2")
    page.click("#replyAll")
    assert page.input_value("#composeTo") == "anya@example.com" and page.input_value("#composeCc") == "petya@example.com"
    page.click("#composeClose")
    open_letter("аккаунт заблокирован")
    says("#warnBar", "адрес чужой")
    tab("settings")
    page.fill("#aiKey", "good-key")
    page.click("#aiForm button")
    says("#aiStatus", "Ключ сохранён")
    assert "good-key" not in (data / "ai.key").read_text()
    tab("mail")
    open_letter("письмо 24")
    open_letter("аккаунт заблокирован")
    page.click("#summary")
    says("#noteText", "Просят срочно")
    assert any(r["kind"] == "ai" and "claude-opus-5-6" in r["text"] for r in web("/log"))


@check("вложения видны без скачивания, пересылка с файлами")
def _():
    open_letter("Снимки и договор")
    page.click("#files button:has-text('Посмотреть') >> nth=0")
    page.wait_for_function("document.querySelector('#viewerBody img')?.naturalWidth > 0")
    page.click("#viewerClose")
    page.click("#files button:has-text('Посмотреть') >> nth=1")
    page.wait_for_selector("#viewerBody iframe")
    page.keyboard.press("Escape")
    page.wait_for_function("$('viewer').hidden")
    page.click("#forward")
    says("#composeFiles", "photo.gif")
    page.fill("#composeTo", "bob@example.com")
    page.click("#composeSend")
    says("#toast", "Письмо отправлено")
    sent = web("/mail")["sent"][-1]["raw"]
    assert "photo.gif" in sent and "doc.pdf" in sent


@check("новое письмо: черновик, вложение, шаблон, подпись, скрытая копия")
def _():
    page.evaluate("api().account_set('one@test.local', 'signature', 'С уважением, Один')")
    page.evaluate("api().account_set('one@test.local', 'group', 'работа')")
    page.evaluate("api().account_set('one@test.local', 'name', 'Рабочая')")
    until(lambda: page.evaluate("state.accounts[0].signature"))
    tab("settings")
    page.fill("#templateName", "Привет")
    page.fill("#templateText", "Добрый день!")
    page.click("#templateForm button")
    until(lambda: setting("templates"))
    tab("mail")
    page.click("#write")
    assert "С уважением, Один" in page.input_value("#composeText")
    page.fill("#composeTo", "bob@example.com")
    page.fill("#composeBcc", "hidden@example.com")
    page.fill("#composeSubject", "Тест")
    page.select_option("#composeTemplate", label="Привет")
    page.set_input_files("#composePick", {"name": "смета.txt", "mimeType": "text/plain", "buffer": b"123"})
    says("#composeSaved", "Черновик сохранён")
    page.click("#composeClose")
    page.click("#folders .folder:has-text('Недописанные')")
    says("#rows", "Тест")
    rows.filter(has_text="Тест").first.click()
    says("#composeFiles", "смета.txt")
    before = len(web("/mail")["sent"])
    page.click("#composeSend")
    until(lambda: len(web("/mail")["sent"]) > before)
    sent = web("/mail")["sent"][-1]
    assert "hidden@example.com" not in sent["raw"] and any("hidden@example.com" in to for to in sent["to"])
    page.click("#folders .folder:has-text('Входящие')")


@check("группы ящиков и фильтры")
def _():
    page.click("#pickerButton")
    says("#pickerList", "работа")
    page.click("#pickerList .option:has-text('работа')")
    says("#listStatus", "из")
    page.click("[data-filter=files]")
    until(lambda: rows.filter(has_text="Снимки и договор").count() and rows.count() < 5)
    page.click("[data-filter=files]")
    page.click("[data-filter=unseen]")
    until(lambda: rows.count() and page.locator("#rows .letter:not(.unread)").count() == 0)
    page.click("[data-filter=unseen]")
    until(lambda: rows.filter(has_text="Снимки и договор").count())
    page.click("#pickerButton")
    page.click("#pickerList .option:has-text('Рабочая')")


@check("отложить письмо и вернуть, правило «сразу в папку»")
def _():
    open_letter("Снимки и договор")
    page.select_option("#later", index=2)
    until(lambda: not rows.filter(has_text="Снимки и договор").count())
    page.click("#folders .folder:has-text('Отложенные')")
    open_letter("Снимки и договор")
    page.select_option("#later", index=1)
    page.click("#folders .folder:has-text('Входящие')")
    until(lambda: rows.filter(has_text="Снимки и договор").count())
    open_letter("Снимки и договор")
    page.select_option("#moreActions", label="Сообщать о письмах отсюда")
    until(lambda: setting("people") == ["info@example.com"])
    open_letter("Встреча в пятницу")
    page.evaluate("""() => { const s = $('moreActions'); s.value = [...s.options].find((o) => o.value.startsWith('rule:&')).value; s.dispatchEvent(new Event('change')); }""")
    until(lambda: setting("folder_rules"))
    until(lambda: len(flags("one@test.local", "&BCAEMAQxBD4EQgQw-")) >= 2, 5)
    web("/put", {"user": "one@test.local", "sender": "Аня", "address": "anya@example.com", "subject": "Ещё одно", "body": "Привет"})
    until(lambda: len(flags("one@test.local", "&BCAEMAQxBD4EQgQw-")) >= 3, 15)
    page.evaluate("save({people: [], folder_rules: []})")


@check("почта без уведомлений: читать можно, коды и окошки молчат")
def _():
    page.evaluate("save({auto_copy: false, people: ['mama@example.com'], folder_rules: []})")
    put = lambda subject, body, sender="mama@example.com": web("/put", {
        "user": "one@test.local", "sender": "Мама", "address": sender, "subject": subject, "body": body})
    codes = lambda: [row["code"] for row in page.evaluate("api().state()")["codes"] if row["account"] == "one@test.local"]
    until(lambda: not windows(cls="CodeCatcherPopup"), 10)
    put("Ваш код", "Ваш код: 771100", "a@shop.example")
    until(lambda: "771100" in codes())
    page.click("#pickerButton")
    line = page.locator("#pickerList .optionline", has_text="Рабочая")
    line.locator(".bell").click()
    until(lambda: line.locator(".bell[aria-pressed=false]").count())
    page.screenshot(path=root / "muted.png")
    until(lambda: not codes())
    time.sleep(1)
    until(lambda: not windows(cls="CodeCatcherPopup"), 10)
    put("Ваш код", "Ваш код: 882200", "a@shop.example")
    put("Тихое письмо", "Привет")
    time.sleep(4)
    assert not codes() and not windows(cls="CodeCatcherPopup")
    if not page.locator("#pickerList").is_visible():
        page.click("#pickerButton")
    page.click("#pickerList .option:has-text('Рабочая')")
    page.click("#reload")
    until(lambda: rows.filter(has_text="Тихое письмо").count())
    # раскладка по папкам работает и у тихой почты
    page.evaluate("save({folder_rules: [{sender: 'mama@example.com', account: 'one@test.local', folder: '&BCAEMAQxBD4EQgQw-'}]})")
    time.sleep(1)
    before = len(flags("one@test.local", "&BCAEMAQxBD4EQgQw-"))
    put("Тихо в папку", "Привет")
    until(lambda: len(flags("one@test.local", "&BCAEMAQxBD4EQgQw-")) > before, 15)
    assert not windows(cls="CodeCatcherPopup")
    page.evaluate("save({people: [], folder_rules: []})")
    page.evaluate("setNotify('one@test.local', true)")
    until(lambda: page.evaluate("state.accounts.find((a) => a.address === 'one@test.local').watch"))
    time.sleep(2)


@check("важный человек: окошко о письме")
def _():
    page.evaluate("save({people: ['mama@example.com']})")
    time.sleep(1)
    web("/put", {"user": "one@test.local", "sender": "Мама", "address": "mama@example.com", "subject": "Позвони", "body": "Привет"})
    until(lambda: windows(cls="CodeCatcherPopup"), 10)
    until(lambda: not windows(cls="CodeCatcherPopup"), 10)


@check("уборка рассылок")
def _():
    tab("clean")
    page.click("#cleanLoad")
    says("#cleanStatus", "Отправителей")
    page.screenshot(path=root / "clean.png")
    row = page.locator("#cleanList .row", has_text="box@sklad.example")
    row.locator("button:has-text('Удалить все')").click()
    until(lambda: not row.count(), 5)
    before = len(flags("one@test.local", "Trash"))
    assert before >= 2


@check("список виден без связи")
def _():
    page.evaluate("api().set_settings({offline: true})")
    tab("mail")
    page.click("#folders .folder:has-text('Входящие')")
    page.click("#reload")
    says("#listStatus", "из")
    saved = page.evaluate("api().cached(box.account, 'INBOX')")
    assert saved["list"]["items"] and saved["folders"]
    assert b"info@example.com" not in b"".join(f.read_bytes() for f in (data / "cache").iterdir()), "сохранённое должно быть зашифровано"


@check("дополнение: темы и правила кодов")
def _():
    (data / "addons").mkdir(exist_ok=True)
    (data / "addons" / "my.json").write_text(json.dumps({"name": "Моё", "themes": [{"name": "Киви", "colors": {
        "bg": "#111100", "surface": "#222200", "text": "#ffffee", "accent": "#ffee00"}}],
        "codes": [{"from": "game2.example", "regex": "KEY=([a-z]+)"}]}, ensure_ascii=False), "utf-8")
    tab("settings")
    says("#addons", "Моё", 5)
    tab("look")
    page.click("#themes button:has-text('Киви')")
    until(lambda: setting("colors")["accent"] == "#ffee00")
    web("/put", {"user": "one@test.local", "sender": "Игра2", "address": "x@game2.example", "subject": "Hi", "body": "KEY=abcdef"})
    tab("codes")
    says("#heroCode", "abcdef", 15)


@check("перенос настроек, обновление, языки")
def _():
    tab("settings")
    page.fill("#movePassword", "короткий")
    page.fill("#movePassword", "longpassword")
    page.click("#moveExport")
    says("#moveStatus", "CodeCatcher.backup")
    backup = data / "Downloads" / "CodeCatcher.backup"
    assert b"test.local" not in backup.read_bytes()
    page.fill("#movePassword", "wrongwrong")
    page.set_input_files("#moveFile", str(backup))
    page.click("#moveImport")
    until(lambda: "Проверяю" not in text("#moveStatus") and "Готово" not in text("#moveStatus"))
    page.fill("#movePassword", "longpassword")
    page.click("#moveImport")
    says("#moveStatus", "Готово, ящиков: 2")
    time.sleep(1.2)
    page.wait_for_function("state.settings !== null")
    tab("settings")
    page.click("#update")
    says("#updateStatus", "99.0.0")
    for code in ("en", "de", "zh"):
        page.evaluate("(c) => api().set_settings({language: c})", code)
        page.reload()
        page.wait_for_function("(c) => lang.code === c && state.settings", arg=code)
        for name in ("codes", "mail", "boxes", "clean", "look", "settings"):
            tab(name)
            time.sleep(0.15)
            left = page.evaluate("""() => { const out = []; const walk = document.createTreeWalker(document.body, 4); let n;
                while ((n = walk.nextNode())) if (/[а-яё]/i.test(n.data.replace(/“[^”]*”|„[^“]*“/g, '')) && !n.parentElement.closest(RAW)) out.push(n.data.trim());
                document.querySelectorAll('[placeholder],[title],[aria-label]').forEach((e) => ['placeholder', 'title', 'aria-label'].forEach((a) => {
                    if (!e.closest('.raw') && /[а-яё]/i.test(e.getAttribute(a) || '')) out.push(e.getAttribute(a)); }));
                return [...new Set(out)]; }""")
            assert not left, f"{code}/{name}: не переведено {left[:20]}"
            if code == "en":
                page.screenshot(path=root / f"en_{name}.png")
    page.evaluate("api().set_settings({language: 'ru'})")
    page.reload()
    page.wait_for_function("lang.code === 'ru' && state.settings")


@check("пароль на вход")
def _():
    global page
    tab("settings")
    page.select_option("#lockKind", "password")
    page.fill("#lockNew", "1234")
    page.click("#lockForm button")
    says("#lockStatus", "Готово")
    close_window()
    until(lambda: not window(), 40)
    subprocess.run([exe], env=env, timeout=10)
    until(window)
    page = attach()
    assert page.locator("#lock").is_visible() and page.evaluate("api().state()").get("locked")
    page.fill("#lockPassword", "bad1")
    page.click("#lockOpen")
    page.wait_for_function("$('lockError').textContent.includes('не подошёл')")
    page.fill("#lockPassword", "1234")
    page.click("#lockOpen")
    page.wait_for_function("$('lock').hidden && state.settings")
    result = page.evaluate("api().lock_set('none', '', '1234')")
    assert result["ok"]


@check("крестик выгружает окно, второй запуск открывает его снова")
def _():
    global page
    close_window()
    until(lambda: not window())
    assert app.poll() is None
    assert subprocess.run([exe], env=env, timeout=10).returncode == 0
    until(window)
    page = attach()


@check("окно прячется на заданные минуты и возвращается сразу")
def _():
    page.evaluate("api().set_settings({keep_minutes: 5})")
    until(lambda: setting("keep_minutes") == 5)
    handle = window()
    close_window()
    until(lambda: not ctypes.windll.user32.IsWindowVisible(handle))
    subprocess.run([exe], env=env, timeout=10)
    until(lambda: ctypes.windll.user32.IsWindowVisible(handle), 3)


@check("замок не мешает отложенной отправке")
def _():
    page.evaluate("api().set_settings({undo_seconds: 20})")
    page.wait_for_function("state.settings.undo_seconds === 20")
    page.evaluate("api().lock_set('password', '1234', '')")
    until(lambda: setting("lock") == "password")
    before = len(web("/mail")["sent"])
    page.evaluate("openCompose({ account: 'one@test.local', to: 'bob@example.com', subject: 'Перед уходом', text: 'Привет' })")
    page.click("#composeSend")
    page.wait_for_function("pending")
    close_window()
    until(lambda: len(web("/mail")["sent"]) == before + 1, 10)
    page.wait_for_function("!$('lock').hidden")
    subprocess.run([exe], env=env, timeout=10)
    page.fill("#lockPassword", "1234")
    page.click("#lockOpen")
    page.wait_for_function("$('lock').hidden")
    assert page.evaluate("api().lock_set('none', '', '1234')")["ok"]


@check("выход закрывает всё")
def _():
    tab("settings")
    page.evaluate("$('quit').click()")
    assert app.wait(10) == 0
    until(lambda: not window())


play.stop()
print(f"\nпрошло {len(passed)}, ошибок {len(failed)}. Данные: {root}")
for row in failed:
    print("-", *row)
sys.exit(bool(failed))
