<div align="center">

<img src="assets/icon.png" width="96" alt="">

# Code Catcher

**The code from your mail is copied before you open the letter.**<br>
A tiny mail app that lives in the tray, catches sign-in codes and lets you paste them with Ctrl+V.

**English** · [Русский](README.ru.md)

[Download](../../releases/latest) · [Features](#what-it-does) · [Memory](#memory-and-speed) · [Security](#security)

[![Code Catcher in 42 seconds](docs/demo.gif)](docs/demo.mp4)

*Click the picture for the full video with sound.*

</div>

## Why

A site says “we sent you a code”. You open the mail tab, wait for it to load, look for the letter among the ads, select six digits, go back.
Code Catcher watches the mailboxes itself: the letter arrives, the code is already in the clipboard.

It is also a normal mail client, so the browser tab with mail can stay closed.

| Codes | Mail |
|---|---|
| ![Codes screen](docs/shots/en/codes.png) | ![Mail screen](docs/shots/en/letter.png) |
| **Fake letters** | **Newsletters** |
| ![Fraud warning](docs/shots/en/fraud.png) | ![Newsletter clean-up](docs/shots/en/clean.png) |

## Memory and speed

The tray part is one small native process. The window is a separate process and is unloaded completely when you close it.

| | Code Catcher | its own first version, in Python |
|---|---|---|
| The whole program, one file | **5.1 MB** | 15.7 MB |
| Memory in the tray, no mailboxes | **2.3 MB** | 23 MB |
| Memory in the tray, 2 mailboxes connected | **5–7 MB** | 24 MB |
| Memory with the window open | **about 185 MB** | 199 MB |
| Window appears after a click | **0.2 s** | 4.1 s |

Windows 11, a test mail server on the same computer, median of three openings. This is private memory of all processes of the program,
the Edge engine included. You can repeat it: [`tests/ui/measure.py`](tests/ui/measure.py). The Python numbers were taken earlier, with an older set of features.
Almost all of the window memory is the Edge engine, and it depends on the video card: from 150 to 210 MB in our runs.

## What it does

**Codes**
- Finds codes made of digits and letters (`481 516`, `K7QF-2MXA`), copies them and shows a small window over other apps.
- Instant delivery (IMAP IDLE), or a check every 0.1–900 seconds, or only when you press a hotkey.
- Shows how long the code is still valid, and clears it from the clipboard after a few minutes.
- “Confirm sign-in” links get their own button. “Was this you?” shows the device and place from the letter.
- “Not a code” and “There was a code here” teach the program. Every service can have its own rule: sound, copy or not.
- Optional: a hotkey that types the code right into the field.

**Mail**
- All mailboxes in one list: folders, search, filters, threads, attachments, pictures and PDF inside the window.
- New letters, reply, reply all, forward. Drafts are saved as you type. Sending and deleting can be undone for a few seconds.
- Snooze a letter, templates, a signature for each mailbox, notifications only from people you choose.
- Mute a mailbox with the bell in the mailbox list: you can still read and send, but its codes and pop-ups stop.
- Rules: send letters straight to a folder, move old code letters to the trash.
- Newsletters: see who writes the most, unsubscribe, delete everything from a sender.

**Translation and AI**
- Translates letters on your computer (Mozilla models, a language is downloaded once) or with DeepL and your key. Also a selected piece, or your reply.
- A short summary of a letter with Claude and your own API key. Off until you add the key.

**Look**
- Black-and-white glass by default, 8 styles, 40 themes, 6 backgrounds, your own colours. White letters turn dark in a dark theme. Sections, folders and buttons you do not need can be switched off.
- English, Русский, Українська, Español, Português, Deutsch, Français, Türkçe, 中文.

![Themes](docs/themes.png)

## Install

Files are on the [releases page](../../releases/latest). They are **not signed** with a paid certificate, so the system warns you the first time.

| System | File | First start |
|---|---|---|
| Windows 10, 11 | `CodeCatcher-Setup.exe`, no administrator rights needed. Or `CodeCatcher-portable.exe`, without installation | SmartScreen: *More info* → *Run anyway* |
| macOS | `CodeCatcher-mac.dmg`, drag the app to Applications | *System Settings → Privacy & Security → Open Anyway* |
| Ubuntu, Debian | `CodeCatcher-linux-amd64.deb`: `sudo apt install ./CodeCatcher-linux-amd64.deb` | — |
| Other Linux | `CodeCatcher-linux-amd64.tar.gz`: `sudo tar -C / -xzf CodeCatcher-linux-amd64.tar.gz`. Needs WebKitGTK 4.1 | — |

> [!NOTE]
> The program is made and tested on Windows. The macOS and Linux versions are new and need testers: please report what breaks.
> On Linux with Wayland, global hotkeys and typing the code may not work, this depends on the desktop.

## Mailboxes

Gmail, Outlook, Yahoo, iCloud, Mail.ru, Yandex, Rambler, AOL, Zoho, GMX, Web.de, Fastmail and 30+ more are known by address.
For another domain, enter its IMAP server.

You need an **app password**, the usual one will not work. The program has links to the right page of each service.
Outlook and Hotmail use the Microsoft sign-in, for which you need your own Client ID (an app registration in Microsoft Entra).

## Security

- There are no servers of ours. The program talks to your mail service directly, over TLS with certificate checks.
- Passwords and the saved letter list are encrypted: on Windows with the system protection (DPAPI). On macOS and Linux the key is a file next to the data that only your user can read.
- Optional password or Windows Hello to open the window.
- Letters open without scripts, tracking pixels are removed, and you see the real address of a link before opening it.
- A warning when a letter calls itself a well-known service but comes from someone else’s address.
- Text leaves your computer only if you turn on DeepL or the AI summary with your own key.
- Settings can be moved to another computer in one file, locked with a password.

Data lives in `%APPDATA%\CodeCatcher`, `~/Library/Application Support/CodeCatcher` or `~/.config/CodeCatcher`.

## Add-ons

Settings → Add-ons opens a folder. Put a JSON file there: it can add themes and rules for codes. It cannot run programs.

```json
{
  "name": "My add-on",
  "themes": [{ "name": "Kiwi", "colors": { "bg": "#111100", "surface": "#222200", "text": "#ffffee", "accent": "#ffee00" } }],
  "codes": [{ "from": "game.example", "regex": "KEY=([a-z]+)" }]
}
```

## Build

[Rust](https://rustup.rs) is needed.

```sh
./build.ps1               # Windows: the program and the installer
sh packaging/mac.sh       # macOS: dmg
sh packaging/linux.sh     # Linux: deb and tar.gz
```

A tag like `v1.0.0` makes GitHub Actions build all three and put them into a release.

```sh
cargo test                # letters, codes, sending
cargo build --profile quick --features fake --target-dir target/fake
python tests/ui/check.py target/fake/quick/codecatcher.exe    # every button, on invented mail
```

The last one needs Windows, Python and `pip install playwright cryptography pillow`. Never share a `fake` build: it trusts the test server.

## Licence

[MIT](LICENSE). `ui/translator` is the [Bergamot](https://github.com/browsermt/bergamot-translator) engine, MPL 2.0.
