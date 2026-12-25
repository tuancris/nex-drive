<p align="center"><img src="assets/nexdrive.png" alt="NexDrive logo" width="112"></p>
<h1 align="center">NexDrive</h1>
<p align="center"><strong>Your Telegram account is already a cloud drive. NexDrive makes it feel like one.</strong><br>Real folders, instant search, a photo timeline and document preview, in a native app that weighs a few megabytes.</p>

<p align="center">
  <a href="https://github.com/tuancris/nex-drive/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/tuancris/nex-drive?label=release&color=1f6feb"></a>
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-1f6feb">
  <img alt="macOS 11 or later" src="https://img.shields.io/badge/macOS-11%2B-555555">
  <img alt="Android 9 or later" src="https://img.shields.io/badge/Android-9%2B-3ddc84">
  <img alt="Written in Rust" src="https://img.shields.io/badge/core-Rust-b7410e">
  <a href="LICENSE"><img alt="Apache 2.0 license" src="https://img.shields.io/badge/license-Apache--2.0-2ea043"></a>
</p>

<p align="center">
  <a href="https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive-Setup.exe"><strong>⬇ Windows</strong></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive.dmg"><strong>⬇ macOS</strong></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive.apk"><strong>⬇ Android</strong></a>
  &nbsp;·&nbsp; <a href="#get-started-in-a-minute">Get started</a>
  &nbsp;·&nbsp; <a href="#faq">FAQ</a>
</p>

![Photos in NexDrive, grouped by month](docs/screenshots/photos.png)

**No Electron. No embedded browser running the interface. No NexDrive server. No new account.** One Rust core does the work on every platform. On Windows the interface is drawn directly with Win32 and Direct2D, on macOS with AppKit and Core Graphics; on Android it is native Jetpack Compose.

| | |
|---|---|
| **10.7 MB** | the whole Windows app, in a single file |
| **3.5 MB** | the Windows installer |
| **6.7 MB** | the macOS disk image, for Apple silicon and Intel together |
| **11.7 MB** | the Android app |
| **0** | servers between you and Telegram |

## Get started in a minute

### Windows

1. [Download `NexDrive-Setup.exe`](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive-Setup.exe), choose your language and click **Next** until it finishes. No administrator rights needed.
2. On your phone, open **Telegram › Settings › Devices › Link Desktop Device** and scan the QR code. That's it.

### macOS

1. [Download `NexDrive.dmg`](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive.dmg), open it and drag NexDrive onto **Applications**. It runs on Apple silicon and Intel Macs with macOS 11 or later.
2. The app is not notarized by Apple yet, so macOS blocks it the first time you open it. Go to **System Settings › Privacy & Security**, scroll down and choose **Open Anyway**. Before macOS 15 you can also right-click the app and choose **Open**.
3. Scan the QR code from **Telegram › Settings › Devices › Link Desktop Device** on your phone.

### Android

1. [Download `NexDrive.apk`](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive.apk) on your phone and open it. Android asks once for permission to install apps from your browser, and may offer to scan the app first, because it does not come from Google Play. NexDrive itself asks for very little: it cannot read your photos, contacts or messages, only the files and folders you pick.
2. Enter your phone number. Telegram sends a login code to the Telegram app **on the same phone**: tap **Open Telegram to get the code**, copy the message and come back. NexDrive fills in the code by itself.

Is Telegram on another device? Choose the QR code on the sign-in screen and scan it from there. The app needs Android 9 or later and a 64-bit ARM phone, which covers nearly every phone sold in recent years.

All of the apps open the same library. Upload on one and it shows up on the other.

### Good to know

There is no new account to create and **no `api_id` or `api_hash` to enter**. On Windows and macOS you can also sign in with your phone number instead of the QR code. Accounts with two-step verification are also asked for their Telegram password.

On Windows, NexDrive opens in the language you chose in the installer; on macOS and Android it follows the system. You can switch between English and Vietnamese on the sign-in screen or in Settings.

Prefer not to install anything? Download [`NexDrive.exe`](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive.exe) and run it. It is a single file, and it follows your Windows display language.

> [!NOTE]
> The Windows files are not signed with a code signing certificate yet, so SmartScreen may warn you. If you downloaded them from this page, choose **More info › Run anyway**. SHA-256 checksums are in `SHA256SUMS.txt`, and in `NexDrive.dmg.sha256` for macOS, on the [Releases](https://github.com/tuancris/nex-drive/releases/latest) page.

## Why NexDrive

- **Fast.** Native code from the network to the pixels. Several parts of a file move at once, and uploads keep flowing in the background while Telegram makes other files wait.
- **Light.** A few megabytes to download. On Windows it uses about 61 MB of RAM with a 25-file sample library open.
- **Private.** The apps talk straight to Telegram. There is no NexDrive server and no NexDrive account.
- **Your folders follow you.** The folder tree is stored on Telegram too. Sign in on another computer or phone and your library is rebuilt.
- **Never compressed.** Photos, videos and documents are stored as the original files. Quick previews are separate small copies.

## Features

| | |
|---|---|
| 🗂 **Real folders** | Nested folders, rename, stars, trash with undo; drag files in from Explorer or Finder and back out, copy them with Ctrl+C or ⌘C straight into a chat, or share them to NexDrive from any Android app |
| 🖼 **Photos and videos** | Monthly timeline, in-app viewer with zoom. Photos open at once from a small quick preview while the original loads; videos stream without a full download (in the app on Android, in your browser on Windows and macOS) |
| 🔗 **Sharing** | Turn files, folders or collections into a link: a Telegram album that anybody with Telegram can look at, or an encrypted NexDrive link with an optional password. [How it works](#sharing) |
| 📚 **Collections** | Group files from different folders without duplicating data |
| ⚡ **Parallel transfers** | Several parts of a file move at once; pause and resume, even after restarting the app |
| 📦 **Large files** | Split automatically above Telegram's limit, then rejoined and verified with BLAKE3 on download |
| 📄 **Document preview** | PDF, Word, Excel, PowerPoint, CSV, text and code open inside the app, no Office needed |
| ✅ **Folder check** | Windows and macOS: compare a folder on your computer with its copy on Telegram, file by file, before you delete anything, and upload what is missing |
| 🔄 **Automatic backup** | Windows and macOS: any folders, while the app is open, in the tray or in the menu bar. Android: the folders you choose, such as the camera's, even when the app is closed, on Wi-Fi only if you like |
| 🔐 **End-to-end encryption** | Optional, covers names, contents and quick previews of new files (Argon2id, XChaCha20-Poly1305) |
| 📱 **Send from your phone** | Post a file to the NexDrive channel in Telegram and it shows up on your computer |
| 🔎 **Accent-insensitive search** | Type `cafe` to find `Café` |
| 👥 **Several accounts** | Sign in to more than one Telegram account; all of them keep syncing and transferring |
| 🔔 **Keeps working** | Close the window and transfers go on in the Windows tray, in the macOS menu bar or behind an Android notification |
| ⬆️ **Automatic updates** | Installed copies look for new, signed versions. Windows and macOS update themselves when you say so; Android opens the download in your browser |
| ♿ **Accessible** | Full keyboard navigation, and names and states for screen readers: UI Automation on Windows, VoiceOver on macOS |
| 🌗 **Appearance** | Light, dark or match the system; English and Vietnamese |

<table>
  <tr>
    <td><img src="docs/screenshots/files.png" alt="File list in the light theme"></td>
    <td><img src="docs/screenshots/dark.png" alt="A spreadsheet preview in the dark theme"></td>
  </tr>
</table>

![NexDrive on macOS](docs/screenshots/macos.png)

<p align="center">
  <img src="docs/screenshots/android-files.png" width="24%" alt="Files on Android">
  <img src="docs/screenshots/android-photos.png" width="24%" alt="Photo timeline on Android">
  <img src="docs/screenshots/android-excel.png" width="24%" alt="A spreadsheet preview on Android">
  <img src="docs/screenshots/android-dark.png" width="24%" alt="The dark theme on Android">
</p>

## Sharing

Right-click something on Windows or macOS, or tap its three dots on Android, and choose **Share**. Two kinds of links:

| | Telegram album | NexDrive link |
|---|---|---|
| **People need** | Telegram, on any device including iPhone | NexDrive for Windows, macOS or Android |
| **They get** | Photos and videos in a chat, sorted by folder. Photos are sent at screen size, or as original files if you choose | The original files and folders. They can look, download, or save them to their own library without downloading anything first |
| **Encrypted** | No. Telegram and everyone with the link can see it | Yes. The key is in the part of the link after `#`, which Telegram's servers are never sent when the link is opened |
| **Password** | No | Optional |

Both can expire, and both can ask you to approve each person in Telegram first. An expired link lets nobody new in; people who already joined stay until you choose **Stop sharing**, which deletes the shared copy. What somebody has already downloaded or saved cannot be taken back.

Every share is a private channel of its own in your Telegram account, separate from your library, and people who open it can see that channel only. NexDrive has to stay open until everything has been posted, and Telegram slows down large shares.

> [!TIP]
> Do not send a NexDrive link through a Telegram chat if Telegram itself must not be able to read the files, unless it has a password that you send some other way.

## How it works

```mermaid
flowchart LR
  A[Files on your computer or phone] -->|split, encrypted if enabled| B[NexDrive]
  B <-->|direct connection| C[(Private channel<br>in your Telegram account)]
  D[Any Telegram app] -->|send files to the channel| C
```

NexDrive creates one private channel in your account and keeps everything there: your files, plus a journal that records the folder tree. The data on your devices is only a fast local copy. **Do not delete this channel.** Deleting it deletes your library.

The [architecture document](docs/ARCHITECTURE.md) has the details.

## FAQ

**Can the NexDrive developer see my files?**
No. You sign in with your own account and your files stay in your own private channel. NexDrive has no server to send data to.

**Can Telegram read them?**
By default, files sit on Telegram's servers like anything else you post in a channel. For more privacy, turn on end-to-end encryption in Settings. Nobody can recover a forgotten encryption password, and files uploaded before you turned it on stay unencrypted.

**What can people see when I share something?**
Only what you put in that share. They never get access to your library, your encryption password or your other shares. In a Telegram channel, members cannot see each other or who is behind it, but you can see who joined.

**Where is my session stored?**
On Windows in `%LOCALAPPDATA%\NexDrive`, encrypted with DPAPI for your Windows account. On macOS in `~/Library/Application Support/NexDrive`, encrypted with a key kept in the same folder, readable only by your user account and tied to that Mac. On Android in the app's private storage, encrypted with a key from the Android Keystore and excluded from phone backups. You can sign out in the app or revoke the session from Telegram's Devices screen.

**How do updates work?**
The app looks at this repository's latest release every few hours. It only accepts a manifest with a valid Ed25519 signature from the NexDrive release key, and on Windows and macOS the SHA-256 of the download has to match too. When a release has no signed manifest for macOS, the Mac app only offers to open the download page. On Android your browser downloads the APK, and Android refuses one that is not signed like the installed app. You can turn the check off in Settings. The portable `NexDrive.exe` tells you about new versions but does not replace itself.

**How do I quit?**
On Windows, closing the window keeps NexDrive in the system tray. Right-click its icon and choose **Quit**, or turn the tray off in Settings. On macOS the red button or `⌘W` keeps it in the menu bar; `⌘Q` quits.

**Could my account be banned?**
There is a risk. Telegram monitors accounts that use third-party apps and may ban them for abuse. Use it reasonably, and always keep another copy of important data somewhere else.

**Is there a macOS or Linux version?**
macOS: yes, [download it here](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive.dmg). It has the same interface and features as the Windows app. Linux: no.

## Keyboard shortcuts

| Windows | macOS | Action |
|---|---|---|
| `Ctrl` `F` | `⌘F` | Search |
| `Ctrl` `U` / `Ctrl` `D` | `⌘U` / `⌘D` | Upload / download |
| `Ctrl` `Shift` `N` | `⇧⌘N` | New folder |
| `F2` / `Delete` | `F2` / `⌘⌫` | Rename / move to trash |
| `Enter` or `Space` | `Return` or `Space` | Open |
| `Tab` / `Shift` `Tab` | `⇥` / `⇧⇥` | Move between controls |
| `Shift` `F10` or Menu key | `⌃Return` or `⇧F10` | Menu for the selected item |
| `F5` | `⌘R` | Sync now |

## Status

NexDrive is an early release. Sharing and the macOS app are new in version 0.6. Use version 0.6 or later on all of your devices: older ones do not know about shares, and cannot open files you saved from somebody else's. Start with files you can afford to lose, and [open an issue](https://github.com/tuancris/nex-drive/issues) if something breaks.

Not available yet: code signing certificates for Windows and macOS.

## For developers

For the Windows app you need Windows 10/11 x64, Rust 1.96 or later and Visual Studio Build Tools (C++). Building the installer also requires NSIS 3. For the macOS app you need Rust 1.96 or later and Xcode's command line tools. The commands are the same on both.

```powershell
git clone https://github.com/tuancris/nex-drive.git
cd nex-drive
cargo run -p nexdrive -- --demo              # local demo library, no Telegram needed
cargo test                                   # runs offline
cargo test -p nex-telegram -- --ignored      # real handshake with Telegram's servers
```

| Path | Contents |
|---|---|
| `app/` | Windows and macOS app: window, rendering, UI, thumbnails. The macOS parts are in `app/src/mac/` |
| `crates/nex-core/` | Data model, SQLite, sync, transfers, encryption, simulated channel |
| `crates/nex-telegram/` | Sign-in, session, storage channel |
| `crates/nex-docs/` | Word, Excel, PowerPoint, CSV and text readers for the previews |
| `crates/nex-android/` | The core as an Android library, driven with JSON over JNI |
| `android/` | Android app (Kotlin, Jetpack Compose) |
| `installer/` | Windows installer (NSIS) |
| `packaging/macos/` | macOS bundle and disk image |

<details>
<summary><strong>Build with your own API key embedded</strong></summary>

The API key is not in the source code, so a build you make yourself asks for one on first launch. To embed a key, create your own at [my.telegram.org/apps](https://my.telegram.org/apps) and run:

```powershell
$env:NEXDRIVE_API_ID = "…"
$env:NEXDRIVE_API_HASH = "…"
powershell -ExecutionPolicy Bypass -File tools\release.ps1   # creates dist\NexDrive-Setup.exe and dist\NexDrive.exe
```

`tools\release-android.ps1` then adds `dist\NexDrive.apk`; the tools and signing key it needs are listed at the top of the script.

On a Mac, with the same two variables set, `tools/release-macos.sh` creates `dist/NexDrive.dmg`; add `--upload` to put it on the GitHub release of the current version.

The scripts also sign an update manifest. In a fork, create your own key first and point the addresses in `app/src/update.rs`, `Update.kt` and `crates/nex-android/src/app.rs` to your repository:

```powershell
cargo run -p nexdrive --example sign_update -- keygen $HOME\.nexdrive\update.key assets\update.pub
```

Never commit these values. A key embedded in an executable can still be extracted by someone with the right skills.

</details>

## License

Copyright 2026 tuancris. Licensed under the [Apache License 2.0](LICENSE).

Icons are based on [Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons) by Microsoft, under the [MIT License](assets/icons/LICENSE).

NexDrive is an independent app that uses the Telegram API. It is not affiliated with or endorsed by Telegram.
