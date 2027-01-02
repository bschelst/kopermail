<p align="center">
  <img src="assets/icons/kopermail.svg" width="112" alt="Kopermail logo">
</p>

<h1 align="center">Kopermail</h1>

<p align="center">
  A fast, native mail client for Microsoft 365, Outlook.com, Gmail, imap and pop3, written in Rust.
</p>

<p align="center">
  <a href="https://github.com/bschelst/kopermail/actions/workflows/test.yml"><img src="https://github.com/bschelst/kopermail/actions/workflows/test.yml/badge.svg" alt="Tests"></a>
  <a href="https://github.com/bschelst/kopermail/releases"><img src="https://img.shields.io/github/v/release/bschelst/kopermail?include_prereleases&label=release&color=c0652e" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-c0652e" alt="License GPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS-555" alt="Platforms">
</p>

<p align="center">
  <a href="https://kopermail.com"><img src="https://img.shields.io/badge/Visit-kopermail.com-c0652e?style=for-the-badge" alt="Visit kopermail.com"></a>
</p>

Kopermail is a desktop mail client that looks and works like Outlook on the web, without
living in a browser tab. It opens in less than 500 ms with your mail already on screen,
because that mail sits in an encrypted local cache. It also stays readable offline.

It signs in to Microsoft the same way you do: through a Chromium-based browser that Kopermail
starts and drives itself. So there is no app registration in your tenant, no admin consent, and
Kopermail never sees your password. If you are looking for Teams in Rust, there is the
[rusty-teams](https://github.com/danieldaeschle/rusty-teams) project.

_"Why did you create this?" "Is it another Rust project"?_

No, it's not. Linux has been my primary desktop for more than 27 years (yes, I'm that old). My employer provides an O365 environment, which worked quite well on Linux through the browser, despite being slow. Lately, however, they started blocking Linux, "just because". I was stuck using multiple laptops to do my work, which was a real burden.

So I went looking for a mail client that runs natively on Linux, but with a "gateway" on Windows and/or Android. That way, I could read and write email from my Linux workstation through a small gateway app on a "support" Windows or Android device. Same gateway app I also use for my Rusty-Teams connection.

That's how Kopermail started, and which I am sharing with the community.

Is it perfect? Nope.

Will it ever be perfect? Nope.

But at least it's helping me a lot for being productive, and maybe it will also help you.


## Kopermail gateway

If you want to use Kopermail with your work accounts, but your work account is also blocking your device, you can try to use the gateway.

This won't work in every situation, but maybe it does, as it depends on how they lock down things.


<img width="2400" height="1080" alt="kopermail-gateway" src="https://github.com/user-attachments/assets/b816e462-ffb6-4962-9bfe-810d322b5262" />


## At a glance

<table>
  <tr>
    <td colspan="3" valign="top">
      <b>New: dictate your mail, with AI to help you write</b><br>
      <sub>Click Dictate and talk. A speech model on your own computer writes it down in 22 languages, also offline. If you want, your AI assistant then corrects what you said. It can also rewrite text, summarise a mail, draft a reply or translate.</sub>
    </td>
  </tr>
  <tr>
    <td width="33%" valign="top">
      <b>Works like Outlook</b><br>
      <sub>Focused and Other, conversations, categories, flags, snooze and a columns layout, as you know them from Outlook.</sub>
    </td>
    <td width="33%" valign="top">
      <b>No app registration</b><br>
      <sub>Signs in through a browser it drives itself. No admin consent in your tenant, and it never sees your password.</sub>
    </td>
    <td width="33%" valign="top">
      <b>Encrypted and offline</b><br>
      <sub>Mail lives in a SQLCipher cache with its key in the system keyring. It opens at once, also without network.</sub>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <b>All your accounts</b><br>
      <sub>Microsoft 365, Outlook.com, Gmail, imap and pop3 side by side, shared mailboxes included.</sub>
    </td>
    <td valign="top">
      <b>More than mail</b><br>
      <sub>Calendar, People, To Do and OneDrive in the same window.</sub>
    </td>
    <td valign="top">
      <b>Signed and encrypted</b><br>
      <sub>S/MIME and PGP: sign what you send, read signed and encrypted mail. S/MIME also encrypts.</sub>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <b>Your old archives</b><br>
      <sub>Open Outlook .pst files read-only, with categories and contacts, and export folders to .pst or .mbox.</sub>
    </td>
    <td valign="top">
      <b>Company PC or phone as gateway</b><br>
      <sub>When your company only trusts its own devices, <code>kopermail-gateway</code> runs the session there, also as an Android app.</sub>
    </td>
    <td valign="top">
      <b>AI on your terms</b><br>
      <sub>Summaries and draft replies through a command-line tool you pick. A local MCP server can only propose drafts.</sub>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <b>In the terminal too</b><br>
      <sub><code>kopermail-tui</code>: mail, calendar, contacts and To Do with the keyboard, the same accounts and gateways.</sub>
    </td>
    <td valign="top">
      <b>Your phone as gateway</b><br>
      <sub>The Android app holds the company session. Pause it on mobile data, start it after a reboot, lock it with your fingerprint.</sub>
    </td>
    <td valign="top">
      <b>Trackers and phishing</b><br>
      <sub>Spy pixels out, tracking out of links, warnings for misleading links and look-alike senders, and a sender check you can verify online.</sub>
    </td>
  </tr>
  <tr>
    <td colspan="3" valign="top">
      <b>Add-ons and themes</b><br>
      <sub>Settings &gt; Add-ons installs themes with one click: colours and pictures for every part of the window. 29 themes so far, from northern lights to kittens. A theme holds no code.</sub>
    </td>
  </tr>
</table>

<p align="right"><sub>More in the <a href="#features">feature overview</a> and the <a href="https://www.kopermail.com/guide/">guide</a>.</sub></p>

<p align="center">
  <img src="docs/screenshots/main.png" width="860" alt="The main window: folders, the message list and a mail in the reading pane">
</p>
<p align="center">
  <img src="docs/screenshots/compose.png" width="860" alt="Writing a mail: the people as tokens in To and Cc, the big Send button and the work hours suggestion">
</p>
<p align="center">
  <img src="docs/screenshots/statistics.png" width="860" alt="The statistics page: the local size of every account, then the totals over all accounts">
</p>
<p align="center">
  <img src="docs/screenshots/themes.png" width="860" alt="Six themes from the gallery: Desert Dusk, Sakura Mist, Deep Ocean, Alpine Morning, Midnight Forest and Kitten Blush">
</p>
<p align="center"><sub>Screenshots from <code>kopermail --demo</code>, with made-up mail.</sub></p>

## Languages

| | Language | In English |
|---|---|---|
| <img src="assets/flags/gb.svg" width="28" alt=""> | English | English |
| <img src="assets/flags/nl.svg" width="28" alt=""> | Nederlands | Dutch |
| <img src="assets/flags/be-vlg.svg" width="28" alt=""> | Vlaams | Flemish |
| <img src="assets/flags/be-vwv.svg" width="28" alt=""> | West-Vlams | West Flemish |
| <img src="assets/flags/de.svg" width="28" alt=""> | Deutsch | German |
| <img src="assets/flags/es.svg" width="28" alt=""> | Español | Spanish |
| <img src="assets/flags/br.svg" width="28" alt=""> | Português (Brasil) | Portuguese (Brazil) |
| <img src="assets/flags/it.svg" width="28" alt=""> | Italiano | Italian |
| <img src="assets/flags/pl.svg" width="28" alt=""> | Polski | Polish |
| <img src="assets/flags/ru.svg" width="28" alt=""> | Русский | Russian |
| <img src="assets/flags/jp.svg" width="28" alt=""> | 日本語 | Japanese |
| <img src="assets/flags/tr.svg" width="28" alt=""> | Türkçe | Turkish |
| <img src="assets/flags/ua.svg" width="28" alt=""> | Українська | Ukrainian |
| <img src="assets/flags/cz.svg" width="28" alt=""> | Čeština | Czech |
| <img src="assets/flags/se.svg" width="28" alt=""> | Svenska | Swedish |
| <img src="assets/flags/dk.svg" width="28" alt=""> | Dansk | Danish |
| <img src="assets/flags/no.svg" width="28" alt=""> | Norsk bokmål | Norwegian |
| <img src="assets/flags/cn.svg" width="28" alt=""> | 简体中文 | Chinese (Simplified) |

Kopermail follows the language of your system, or you choose one in Settings > Regional. What is not
yet in West Flemish comes from Flemish and Dutch.

### Help with translating

Do you see a wrong word, or is your language not in the list? You can help on GitHub, you don't have to
be a programmer:

1. Open the file of your language in [`locales/`](locales) and press the pencil.
2. Change the text on the right side.
3. Send it as a pull request.

A new language starts as a copy of `locales/en.json`, and it does not have to be complete.
[docs/TRANSLATING.md](docs/TRANSLATING.md) has the details.

## Features

A short tour. The [guide on kopermail.com](https://www.kopermail.com/guide/) explains every part
step by step.

| Area | What you get | Guide |
|---|---|---|
| Mail | Focused and Other, conversations, categories, flags, snooze, rules, quote folding, a columns layout | [Reading](https://www.kopermail.com/guide/reading), [Rules](https://www.kopermail.com/guide/rules) |
| Search | Search with operators like `from:` and `has:attachment`, in a folder, a mailbox or everywhere, and on the server | [Search](https://www.kopermail.com/guide/search) |
| Writing | Rich text, dictation on your own computer, signatures, templates, send later, reply reminders, S/MIME and PGP | [Writing](https://www.kopermail.com/guide/writing), [Templates](https://www.kopermail.com/guide/templates) |
| Accounts | Microsoft 365, Outlook.com, Gmail, imap and pop3, shared mailboxes, CalDAV and CardDAV | [Accounts](https://www.kopermail.com/guide/accounts) |
| Calendar, People, To Do, OneDrive | In the same window as your mail | [Calendar](https://www.kopermail.com/guide/calendar), [People](https://www.kopermail.com/guide/people), [OneDrive](https://www.kopermail.com/guide/onedrive) |
| Archives | Open Outlook `.pst` files, export to `.mbox`, import and backup | [Archives](https://www.kopermail.com/guide/archives) |
| Gateway | Run the session on a company PC or an Android phone when your company only trusts its own devices | [Gateway](https://www.kopermail.com/guide/gateway) |
| Terminal | `kopermail-tui`: mail, calendar, contacts and To Do with the keyboard | [Terminal](https://www.kopermail.com/guide/terminal) |
| Settings | Themes and add-ons, notifications, shortcuts, translation with DeepL or LibreTranslate, AI through a tool you pick, a local MCP server | [Settings](https://www.kopermail.com/guide/settings) |

## Privacy and security

- Tokens stay in memory and are never written to disk. Passwords and keys go into the system
  keyring.
- The mail cache is an encrypted SQLCipher database, its key is in the system keyring.
- Mail is shown with scripts off and remote pictures blocked until you allow them. Trackers and
  tracking in links can be removed, misleading links and look-alike senders get a warning.
- Kopermail talks to the browser over a pipe, not a network port, so no other program can attach.
- An optional PIN or pattern locks the window.
- On Windows an update only goes in when it carries our signature.

The details are in the [security guide](https://www.kopermail.com/guide/security). Found a
security problem? Report it privately, see [SECURITY.md](SECURITY.md).

## Install

Download the latest version from the [Releases page](https://github.com/bschelst/kopermail/releases)
or from [kopermail.com](https://www.kopermail.com/):

| Platform | Files |
|---|---|
| Linux | `.AppImage`, `.deb`, `.rpm`, Arch `.pkg.tar.zst`, `.flatpak`, `.tar.gz` |
| Windows | `-setup.zip` (installs without admin rights and updates itself), or a `.zip` with the `.exe` |
| macOS | `.zip` with `Kopermail.app`, Apple Silicon and macOS 14 or newer |
| Gateway | Linux packages, a Windows setup, a macOS `.tar.gz` and an Android `.apk` |
| Terminal | `kopermail-tui` for Linux, macOS and Windows |

On a Mac you can also install it with [Homebrew](https://github.com/bschelst/homebrew-tap):

```bash
brew tap bschelst/tap
brew trust bschelst/tap
brew install --cask kopermail                  # the app
brew install kopermail-tui kopermail-gateway   # terminal version and gateway, if you want them
```

`brew upgrade` brings the new versions.

For a Microsoft account you also need Microsoft Edge, Google Chrome or Chromium. The
[install guide](https://www.kopermail.com/guide/install) has the steps for every platform,
including how to open the unsigned macOS app the first time.

## Build from source

You need a recent stable Rust toolchain. On Debian or Ubuntu, install the headers first:

```sh
sudo apt install cmake clang pkg-config libfontconfig-dev libfreetype-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcb1-dev
```

Then:

```sh
cargo build -p app --release
./target/release/kopermail
```

- Windows needs the gpui patches: run `scripts/build-windows.sh` in Git Bash (with `jq`).
- Dictate is built with whisper.cpp, so Windows and macOS need CMake and LLVM (clang) too.
- The terminal version is `cargo build -p tui --release`.
- `kopermail --demo` starts with made-up mail and no sign-in.
- Linux packages come from `packaging/linux/package.sh`, the macOS bundle from
  `scripts/build-macos.sh` (Apple Silicon). For an Intel Mac:
  `MACOS_TARGET=x86_64-apple-darwin scripts/build-macos.sh crates/app kopermail`.

## What is not there (yet)

- Groups, and changes in the In-Place Archive (it can be read).
- Signatures stored in Outlook, and setting an Outlook reaction yourself: Microsoft has no
  public API for them.
- Browsers installed as a Snap.
- The Windows and macOS builds are newer than the Linux one, so tell us what breaks.

## License

Kopermail is free software under the [GNU General Public License v3.0](LICENSE).

The `.pst` reader and writer in `crates/pst` is written from Microsoft's open MS-PST specification and is GPL like the rest. The flags are from the flag-icons
project, under the MIT license, see [assets/flags/LICENSE](assets/flags/LICENSE).
