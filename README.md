<p align="center"><img src="assets/nexdrive.png" alt="NexDrive logo" width="112"></p>
<h1 align="center">NexDrive</h1>
<p align="center"><strong>Turn your Telegram account into a drive for photos, videos and documents.</strong><br>Install it, scan a QR code, start using it.</p>

<p align="center">
  <a href="https://github.com/tuancris/nex-drive/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/tuancris/nex-drive?label=release&color=1f6feb"></a>
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-1f6feb">
  <img alt="Written in Rust" src="https://img.shields.io/badge/Rust-Win32%20%2B%20Direct2D-b7410e">
  <a href="LICENSE"><img alt="Apache 2.0 license" src="https://img.shields.io/badge/license-Apache--2.0-2ea043"></a>
</p>

<p align="center">
  <a href="https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive-Setup.exe"><strong>⬇ Download NexDrive for Windows</strong></a>
  · <a href="#get-started-in-a-minute">Get started</a>
  · <a href="#faq">FAQ</a>
</p>

![Photos in NexDrive, grouped by month](docs/screenshots/photos.png)

## Get started in a minute

1. [Download `NexDrive-Setup.exe`](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive-Setup.exe), choose your language and click **Next** until it finishes. No administrator rights needed.
2. On your phone, open **Telegram › Settings › Devices › Link Desktop Device** and scan the QR code. That's it.

There is no new account to create and **no `api_id` or `api_hash` to enter**. If you can't scan the code, sign in with your phone number instead. Accounts with two-step verification are also asked for their Telegram password.

NexDrive opens in the language you chose in the installer. You can switch between English and Vietnamese on the sign-in screen or in Settings.

Prefer not to install anything? Download [`NexDrive.exe`](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive.exe) and run it. It is a single file, and it follows your Windows display language.

> [!NOTE]
> The files are not signed with a code signing certificate yet, so Windows SmartScreen may warn you. If you downloaded them from this page, choose **More info › Run anyway**. SHA-256 checksums are in `SHA256SUMS.txt` on the [Releases](https://github.com/tuancris/nex-drive/releases/latest) page.

## Why NexDrive

- **Light.** One executable of a few MB, drawn directly with Win32 and Direct2D, with no embedded browser. It uses about 61 MB of RAM with a 25-file sample library open.
- **Private.** The app talks straight to Telegram. There is no NexDrive server and no NexDrive account.
- **Your folders survive a new PC.** The folder tree is stored on Telegram too. Sign in on another machine and your library is rebuilt.

## Features

| | |
|---|---|
| 🗂 **Real folders** | Nested folders, rename, stars, trash with undo; drag files in from Explorer and back out |
| 🖼 **Photos and videos** | Monthly timeline, in-app viewer with zoom; videos stream in your browser without a full download |
| 📚 **Collections** | Group files from different folders without duplicating data |
| ⚡ **Parallel transfers** | Several parts of a file move at once; pause and resume, even after restarting the app |
| 📦 **Large files** | Split automatically above Telegram's limit, then rejoined and verified with BLAKE3 on download |
| 📄 **Document preview** | PDF, Word, Excel, PowerPoint, CSV, text and code open inside the app, no Office needed |
| 🔄 **Folder backup** | Choose folders on your PC and new files are uploaded while the app is open or in the tray |
| 🔐 **End-to-end encryption** | Optional, covers names and contents of new files (Argon2id, XChaCha20-Poly1305) |
| 📱 **Send from your phone** | Post a file to the NexDrive channel in Telegram and it shows up on your PC |
| 🔎 **Accent-insensitive search** | Type `cafe` to find `Café` |
| 👥 **Several accounts** | Sign in to more than one Telegram account; all of them keep syncing and transferring |
| 🔔 **System tray** | Close the window and transfers go on; optionally start with Windows |
| ⬆️ **Automatic updates** | Installed copies download new versions and check their signature; you choose when to restart |
| ♿ **Accessible** | Full keyboard navigation, and names and states for screen readers through UI Automation |
| 🌗 **Appearance** | Light, dark or match Windows; English and Vietnamese |

<table>
  <tr>
    <td><img src="docs/screenshots/files.png" alt="File list in the light theme"></td>
    <td><img src="docs/screenshots/dark.png" alt="A photo folder in the dark theme"></td>
  </tr>
</table>

## How it works

```mermaid
flowchart LR
  A[Files on your PC] -->|split, encrypted if enabled| B[NexDrive]
  B <-->|direct connection| C[(Private channel<br>in your Telegram account)]
  D[Your phone] -->|send files to the channel| C
```

NexDrive creates one private channel in your account and keeps everything there: your files, plus a journal that records the folder tree. The data on your PC is only a fast local copy. **Do not delete this channel.** Deleting it deletes your library.

The [architecture document](docs/ARCHITECTURE.md) has the details.

## FAQ

**Can the NexDrive developer see my files?**
No. You sign in with your own account and your files stay in your own private channel. NexDrive has no server to send data to.

**Can Telegram read them?**
By default, files sit on Telegram's servers like anything else you post in a channel. For more privacy, turn on end-to-end encryption in Settings. Nobody can recover a forgotten encryption password, and files uploaded before you turned it on stay unencrypted.

**Where is my session stored?**
In `%LOCALAPPDATA%\NexDrive`, encrypted with DPAPI for your Windows account. You can sign out in the app or revoke the session from Telegram's Devices screen.

**How do updates work?**
The app looks at this repository's latest release every few hours. It only runs an installer whose manifest carries a valid Ed25519 signature from the NexDrive release key and whose SHA-256 matches. You can turn the check off in Settings. The portable `NexDrive.exe` tells you about new versions but does not replace itself.

**How do I quit?**
Closing the window keeps NexDrive in the system tray. Right-click its icon and choose **Quit**, or turn the tray off in Settings.

**Could my account be banned?**
There is a risk. Telegram monitors accounts that use third-party apps and may ban them for abuse. Use it reasonably, and always keep another copy of important data somewhere else.

**Is there a macOS or Linux version?**
Not yet. macOS is planned.

## Keyboard shortcuts

| Keys | Action |
|---|---|
| `Ctrl` `F` | Search |
| `Ctrl` `U` / `Ctrl` `D` | Upload / download |
| `Ctrl` `Shift` `N` | New folder |
| `F2` / `Delete` | Rename / move to trash |
| `Enter` or `Space` | Open |
| `Tab` / `Shift` `Tab` | Move between controls |
| `Shift` `F10` or Menu key | Menu for the selected item |
| `F5` | Sync now |

## Status

NexDrive is an early release. Start with files you can afford to lose, and [open an issue](https://github.com/tuancris/nex-drive/issues) if something breaks.

Not available yet: a code signing certificate, macOS.

## For developers

You need Windows 10/11 x64, Rust 1.96 or later and Visual Studio Build Tools (C++). Building the installer also requires NSIS 3.

```powershell
git clone https://github.com/tuancris/nex-drive.git
cd nex-drive
cargo run -p nexdrive -- --demo              # local demo library, no Telegram needed
cargo test                                   # runs offline
cargo test -p nex-telegram -- --ignored      # real handshake with Telegram's servers
```

| Path | Contents |
|---|---|
| `app/` | Window, rendering, UI, thumbnails, DPAPI |
| `crates/nex-core/` | Data model, SQLite, sync, transfers, encryption, simulated channel |
| `crates/nex-telegram/` | Sign-in, session, storage channel |
| `installer/` | Windows installer (NSIS) |

<details>
<summary><strong>Build with your own API key embedded</strong></summary>

The API key is not in the source code, so a build you make yourself asks for one on first launch. To embed a key, create your own at [my.telegram.org/apps](https://my.telegram.org/apps) and run:

```powershell
$env:NEXDRIVE_API_ID = "…"
$env:NEXDRIVE_API_HASH = "…"
powershell -ExecutionPolicy Bypass -File tools\release.ps1   # creates dist\NexDrive-Setup.exe and dist\NexDrive.exe
```

The script also signs the update manifest. In a fork, create your own key first and point `MANIFEST` and `PAGE` in `app/src/update.rs` to your repository:

```powershell
cargo run -p nexdrive --example sign_update -- keygen $HOME\.nexdrive\update.key assets\update.pub
```

Never commit these values. A key embedded in an executable can still be extracted by someone with the right skills.

</details>

## License

Copyright 2026 tuancris. Licensed under the [Apache License 2.0](LICENSE).

Icons are based on [Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons) by Microsoft, under the [MIT License](assets/icons/LICENSE).

NexDrive is an independent app that uses the Telegram API. It is not affiliated with or endorsed by Telegram.
