"""Память и скорость на поддельной почте, два ящика: python tests/ui/measure.py программа.exe (сборка --release --features fake)"""
import ctypes
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
from ctypes import wintypes
from pathlib import Path

from demo import ME, WORK

exe = str(Path(sys.argv[1]).resolve())
user, kernel = ctypes.windll.user32, ctypes.windll.kernel32
kernel.OpenProcess.restype = wintypes.HANDLE
kernel.QueryFullProcessImageNameW.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)]
kernel.CloseHandle.argtypes = [wintypes.HANDLE]
root = Path(tempfile.mkdtemp(prefix="codecatcher-measure-"))
data = root / "data"
data.mkdir()
(data / "settings.json").write_text(json.dumps({"language": "en", "onboarded": True, "autostart": False, "sound": False, "popup": False, "auto_copy": False, "hotkey": "Ctrl+Alt+F11"}))
env = dict(os.environ, CODECATCHER_DATA=str(data), CODECATCHER_CA=str(root / "ca.pem"))


def memory(pid):
    """Собственная память всех процессов программы вместе с движком Edge, МБ."""
    script = (f"$a=Get-CimInstance Win32_Process;$ids=@({pid});do{{$n=@($a|?{{$ids -contains $_.ParentProcessId -and $ids -notcontains $_.ProcessId}}|% ProcessId);$ids+=$n}}while($n.Count);"
              "'{0:N1}' -f (($ids|%{(Get-Process -Id $_ -EA 0).PrivateMemorySize64}|Measure-Object -Sum).Sum/1MB)")
    return float(subprocess.run(["powershell", "-NoProfile", "-Command", script], capture_output=True, text=True).stdout.strip().replace(",", ".").replace("\xa0", ""))


def window():
    """Видимое окно именно этой сборки: рядом может работать обычная копия программы."""
    found = []

    def look(handle, _):
        if user.IsWindowVisible(handle) and user.GetWindowTextLengthW(handle):
            pid, name, size = wintypes.DWORD(), ctypes.create_unicode_buffer(1024), wintypes.DWORD(1024)
            user.GetWindowThreadProcessId(handle, ctypes.byref(pid))
            process = kernel.OpenProcess(0x1000, False, pid.value)
            if process:
                if kernel.QueryFullProcessImageNameW(process, 0, name, ctypes.byref(size)) and name.value.lower() == exe.lower():
                    found.append(handle)
                kernel.CloseHandle(process)
        return True

    user.EnumWindows(ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)(look), 0)
    return found[0] if found else 0


def wait(what, seconds=20):
    end = time.time() + seconds
    while not what():
        assert time.time() < end, "не дождался"
        time.sleep(0.01)


assert not window(), "эта сборка уже запущена"
server = subprocess.Popen([sys.executable, str(Path(__file__).with_name("demo.py")), "--serve", "en", str(root)], stdout=subprocess.PIPE)
app = None
try:
    assert server.stdout.readline().strip() == b"ready"
    app = subprocess.Popen([exe, "--tray"], env=env)
    time.sleep(3)
    print("в трее, ящиков нет:", memory(app.pid))
    # ящики подключаем через то же окно
    env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = "--remote-debugging-port=9222"
    app.kill()
    app = subprocess.Popen([exe], env=env)
    from playwright.sync_api import sync_playwright
    wait(window)
    time.sleep(2)
    with sync_playwright() as play:
        page = play.chromium.connect_over_cdp("http://127.0.0.1:9222").contexts[0].pages[0]
        page.wait_for_function("state.settings !== null")
        for address in (ME, WORK):
            page.click("nav [data-tab=boxes]")
            page.fill("#address", address)
            page.fill("#password", "test pass")
            page.fill("#host", "localhost")
            page.click("#addButton")
            page.wait_for_function("(a) => state.accounts.some((x) => x.address === a)", arg=address)
        page.evaluate("$('quit').click()")
        app.wait(10)
    del env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]
    app = subprocess.Popen([exe, "--tray"], env=env)
    time.sleep(8)
    print("в трее, 2 ящика:", memory(app.pid))
    opened, sizes = [], []
    for _ in range(3):
        start = time.time()
        subprocess.Popen([exe], env=env)
        wait(window)
        opened.append(time.time() - start)
        time.sleep(4)
        sizes.append(memory(app.pid))
        user.PostMessageW(window(), 0x10, 0, 0)
        wait(lambda: not window())
        time.sleep(1.5)
    print("окно открыто:", statistics.median(sizes), "появилось за, с:", round(statistics.median(opened), 2))
    time.sleep(4)
    print("снова в трее:", memory(app.pid))
finally:
    if app and app.poll() is None:
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(app.pid)], capture_output=True)
    server.kill()
