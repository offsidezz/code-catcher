"""Собрать все русские тексты программы для словарей ui/lang.

python tests/ui/strings.py          -> чего не хватает в en.json и что в нём лишнее
"""

import json
import re
import sys
from html.parser import HTMLParser
from pathlib import Path

root = Path(__file__).resolve().parents[2]
RU = re.compile("[а-яё]", re.I)
found: dict[str, None] = {}


def add(text):
    text = text.strip()
    if RU.search(text):
        found.setdefault(text)


class Page(HTMLParser):
    skip = 0

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        self.skip = tag in ("script", "style")
        for name in ("placeholder", "aria-label", "title"):
            add(attrs.get(name) or "")

    def handle_data(self, data):
        if not self.skip:
            add(data)


def template(body):
    """`текст ${выражение}` -> «текст {}», вложенные строки собираются отдельно."""
    out, i = "", 0
    while i < len(body):
        if body.startswith("${", i):
            depth, start = 1, i + 2
            i = start
            while depth:
                depth += {"{": 1, "}": -1}.get(body[i], 0)
                i += 1
            script(body[start:i - 1])
            out += "{}"
        else:
            out += body[i]
            i += 1
    return out


def script(code):
    i = 0
    while i < len(code):
        c = code[i]
        if code.startswith("//", i):
            i = code.find("\n", i) % (len(code) + 1)
        elif code.startswith("/*", i):
            i = code.index("*/", i) + 2
        elif c == "/" and re.search(r"[(,=:!&|?\[]\s*$", code[max(0, i - 5):i]):  # регулярное выражение
            i += 1
            inside = False
            while code[i] != "/" or inside:
                inside = {"[": True, "]": False}.get(code[i], inside)
                i += 2 if code[i] == "\\" else 1
            i += 1
        elif c in "'\"":
            end = i + 1
            while code[end] != c:
                end += 2 if code[end] == "\\" else 1
            add(code[i + 1:end].replace("\\n", "\n").replace("\\'", "'"))
            i = end + 1
        elif c == "`":
            end, depth = i + 1, 0
            while code[end] != "`" or depth:
                if code.startswith("${", end):
                    depth += 1
                    end += 1
                elif code[end] == "}" and depth:
                    depth -= 1
                end += 2 if code[end] == "\\" else 1
            add(template(code[i + 1:end]).replace("\\n", "\n"))
            i = end + 1
        else:
            i += 1


RUST = re.compile(r'//[^\n]*|r#+".*?"#+|r"[^"]*"|\'(?:\\.|[^\\\'])\'|"((?:[^"\\]|\\.)*)"', re.S)
WORDS = {"мин", "хв", "сек", "ключ всегда 32 байта", "яндекс", "сбербанк", "госуслуги", "вконтакте"}  # части поиска кодов, на экран не попадают


def rust(code):
    for m in RUST.finditer(code.split("#[cfg(test)]")[0]):
        text = re.sub(r"\\\n\s*", "", m[1] or "").replace('\\"', '"').replace("\\n", "\n")
        if "(?i)" not in text and "\\" not in text and text not in WORDS:
            add(re.sub(r"\{[^}]*\}", "{}", text))


Page().feed((root / "ui/ui.html").read_text("utf-8"))
for name in ("ui", "look", "compose", "more", "translate"):
    script((root / f"ui/{name}.js").read_text("utf-8"))
for name in ("api", "agent", "ai", "accounts", "browse", "clues", "config", "error", "feed", "http", "imap", "mail", "oauth", "providers", "send", "setup",
             "sys", "translate", "update", "util", "vault", "win", "window"):
    path = root / f"src/{name}.rs"
    if path.exists():
        rust(path.read_text("utf-8"))

if __name__ == "__main__":
    book = json.loads((root / "ui/lang/en.json").read_text("utf-8"))
    missing = [k for k in found if k not in book]
    print(*map(json.dumps, []), *(json.dumps(k, ensure_ascii=False) for k in missing), sep="\n")
    print(f"всего {len(found)}, не хватает {len(missing)}, лишних {sum(k not in found for k in book)}", file=sys.stderr)
