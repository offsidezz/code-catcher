"""Собирает ролик: python docs/video/make.py en|ru папка_снимков память_МБ размер_МБ итог.mp4

Снимки делает tests/ui/demo.py. Музыка считается здесь же, чужих записей нет. Нужны ffmpeg и Edge."""
import subprocess
import sys
import tempfile
import wave
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import quote

import numpy as np

FPS, RATE, WORKERS = 30, 44100, 3
HERE = Path(__file__).resolve().parent


def music(path, seconds):
    t = np.arange(int(seconds * RATE)) / RATE
    mix, noise = np.zeros_like(t), np.random.default_rng(7)

    def add(at, sound, volume):
        start = int(at * RATE)
        sound = sound[:len(mix) - start]
        mix[start:start + len(sound)] += sound * volume

    span = lambda length: np.arange(int(length * RATE)) / RATE
    k = span(.3)
    kick = np.sin(2 * np.pi * (45 * k + 9 * (1 - np.exp(-k * 28)))) * np.exp(-k * 11)
    h = span(.06)
    hat = np.diff(noise.standard_normal(len(h) + 1)) * np.exp(-h * 75)
    c = span(.18)
    clap = noise.standard_normal(len(c)) * np.exp(-c * 26)
    chords = [(45, 60, 64, 69), (41, 57, 60, 65), (48, 60, 64, 67), (43, 59, 62, 67)]
    tone = lambda note, x: np.sin(2 * np.pi * 440 * 2 ** ((note - 69) / 12) * x)
    for beat in range(int((seconds - 2) * 2)):
        at, chord = beat / 2, chords[beat // 4 % 4]
        busy = at >= 5.5  # до появления окошка только тихое ожидание
        x = span(.45)
        add(at, np.tanh(2.2 * tone(chord[0] - 12, x)) * np.exp(-x * 5), .16 if busy else .1)
        if busy:
            add(at, kick, .55)
            add(at + .25, hat, .07)
            if beat % 2:
                add(at, clap, .07)
        for step in range(4 if busy else 1):
            x = span(.3)
            add(at + step / 8, (tone(chord[1 + (beat + step) % 3] + 12, x) + .3 * tone(chord[1 + (beat + step) % 3] + 24, x)) * np.exp(-x * 12), .07)
    for i in range(10):  # письма шлёпаются
        add(1.6 + i * .3, clap[:4000], .16)
    x = span(.7)
    for n, note in enumerate((76, 81, 88)):  # окошко появилось
        add(5.5 + n * .07, tone(note, x) * np.exp(-x * 6), .2)
    x = span(.08)
    for i in range(6):  # цифры встают на места
        add(7.5 + i * .125, tone(84 + i * 2, x) * np.exp(-x * 40), .3)
    mix *= np.clip((seconds - t) / 1.5, 0, 1)
    data = (np.tanh(mix * 1.1) * 30000).astype("<i2")
    with wave.open(str(path), "wb") as file:
        file.setnchannels(1), file.setsampwidth(2), file.setframerate(RATE)
        file.writeframes(data.tobytes())


def render(url, part, frames):
    from playwright.sync_api import sync_playwright
    pipe = subprocess.Popen(["ffmpeg", "-y", "-loglevel", "error", "-f", "image2pipe", "-c:v", "mjpeg", "-r", str(FPS), "-i", "-",
                             "-c:v", "libx264", "-preset", "fast", "-crf", "17", "-pix_fmt", "yuv420p", str(part)], stdin=subprocess.PIPE)
    with sync_playwright() as play:
        page = play.chromium.launch(channel="msedge").new_page(viewport={"width": 1920, "height": 1080})
        page.goto(url, wait_until="load")
        page.evaluate("Promise.all([...document.images].map((i) => i.decode()))")
        for n in frames:
            page.evaluate("(t) => frame(t)", n / FPS)
            pipe.stdin.write(page.screenshot(type="jpeg", quality=95))
    pipe.stdin.close()
    assert pipe.wait() == 0


def main(lang, shots, tray, size, out):
    url = (HERE / "scene.html").as_uri() + "#" + quote("|".join([lang, Path(shots).resolve().as_uri(), tray, size]))
    if out.endswith(".png"):  # проверка: python make.py … кадры.png 3 8 12
        from playwright.sync_api import sync_playwright
        with sync_playwright() as play:
            page = play.chromium.launch(channel="msedge").new_page(viewport={"width": 1920, "height": 1080})
            page.goto(url, wait_until="load")
            for t in sys.argv[6:]:
                page.evaluate("(t) => frame(t)", float(t))
                page.screenshot(path=out.replace(".png", f"_{t}.png"))
        return
    seconds, folder = 42, Path(tempfile.mkdtemp())
    total = seconds * FPS
    parts = [folder / f"{i}.mp4" for i in range(WORKERS)]
    with ThreadPoolExecutor(WORKERS) as pool:
        list(pool.map(lambda i: render(url, parts[i], range(total * i // WORKERS, total * (i + 1) // WORKERS)), range(WORKERS)))
    (folder / "list.txt").write_text("".join(f"file '{p.as_posix()}'\n" for p in parts))
    music(folder / "music.wav", seconds)
    subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i", str(folder / "list.txt"), "-i", str(folder / "music.wav"),
                    "-c:v", "copy", "-c:a", "aac", "-b:a", "160k", "-shortest", "-movflags", "+faststart", out], check=True)


main(*sys.argv[1:6])
