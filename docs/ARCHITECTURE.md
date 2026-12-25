# NexDrive architecture

Status: implemented as described here, 2026-12-24. Sign-in works with a real Telegram account. Items marked **needs testing** have not been verified yet.

## 1. Sign-in

- The app ships with NexDrive's own `api_id`/`api_hash`. Users never have to visit my.telegram.org.
- Windows and macOS: QR code by default, with phone number + code as the fallback. Android: the other way around, because Telegram usually runs on the same phone and cannot scan its own screen. Both support the two-step verification password.
- There is no NexDrive account and no NexDrive server. Signing in to Telegram is all it takes.
- `api_id`/`api_hash` are read from environment variables at build time (`tools/release.ps1`, `tools/release-macos.sh`) and are never committed. They can still be extracted from the exe, so they are not treated as an absolute secret.
- The session is a custom implementation of the grammers `Session` trait, encrypted with DPAPI for the Windows user, or on macOS with a key file tied to the Mac (see below). The bundled `SqliteSession` is not used.
- A QR code expires after about 30 seconds: it is refreshed automatically, and DC migration and `SESSION_PASSWORD_NEEDED` are handled.

## 2. Storage model

One vault = one private channel. Folders are NexDrive data, not Telegram channels.

The channel contains four kinds of messages:

| Kind | Contents |
|---|---|
| Object | A file with a small caption: format version, UUID, original name, folder UUID at upload time, part index |
| Journal | Append-only batches of operations: create/rename/move/star/delete |
| Snapshot | A compressed copy of the whole folder tree, written periodically so the journal does not have to be read from the start |
| Preview pack | Small copies of up to 36 pictures in one file, see section 3 |

- The local SQLite database is a projection for fast reads. On a new PC, NexDrive reads the latest snapshot and then replays the journal.
- If both the snapshots and the journal are lost, scanning captions still recovers the files, their names and their original folders.
- Moving 1,000 files is one journal batch, with no forwarding or re-uploading.
- Multiple devices: message ID order in the channel is the shared order and the last operation wins, so no logical clock is needed. Unsent operations are reapplied after every pull. If two devices create a folder cycle, the state is rebuilt from the channel.
- Message prefixes: `nx1j` journal, `nx1f` file, `nx1s` snapshot (every 500 messages), `nx1e` the outer encryption wrapper.
- Files without a prefix, posted by the user from a Telegram app, are added to the root folder with an ID derived from the message ID.
- Files larger than 4000 × 512 KiB = 2,097,152,000 bytes (regular accounts) are split into volumes. Premium accounts use 8000 parts.
- File names and the folder tree are stored in plaintext in the channel unless vault encryption is on.

**Needs testing:** real-world caption length, rebuild speed from a large channel, behavior when two devices write at the same time.

## 3. File transfers

- Calls `upload.getFile` / `upload.saveBigFilePart` directly to control parallelism, instead of the sequential `iter_download`.
- Up to 3 files at once with 8 parts each, over 3 connections that share one auth key. A limit of 8 data requests is halved when Telegram throttles data and grows gradually up to 12.
- Uploading data and posting messages are separate steps with separate flood waits. While posting has to wait, up to 60 files upload ahead.
- Finished files are posted in groups of up to 10 (`messages.uploadMedia`, then `messages.sendMultiMedia`). Each stays a separate, uncompressed message. If Telegram rejects a group, its files are posted one by one.
- Measured on 2026-12-23: Telegram counts files, not requests. Single and grouped posting both hit a flood wait after about 50 files, so grouping saves requests but does not raise that limit.
- A bitmap of finished parts is stored in SQLite. Telegram keeps unfinished parts for only a few minutes to a few hours; after that, the upload starts over.
- Resuming requires checking that the source file has not changed.
- Downloads go to a temporary file, which is renamed only after its size and BLAKE3 hash are verified.
- Uploading, posting, downloading and the viewer wait separately, so a pause for uploads does not stop a picture from opening. All these waits are persisted and still apply after the app restarts. After a posting wait of a minute or more, posting is spaced out for a while.
- A download request without an answer after 8 seconds is sent again over another connection.
- An interrupted download keeps its finished parts in a sidecar file and continues from there.
- Expired media references are fetched again from the message ID.

### Quick previews

- Each picture gets a thumbnail and a copy of at most 1600 px. They are collected into a pack of up to 36 pictures or 12 MB, posted as `nexdrive-previews.bin`, so 1,500 pictures cost about 42 messages instead of 1,500.
- A pack holds all thumbnails first and the larger copies after them. A grid reads one small range for many pictures; the viewer reads only the copy it shows.
- For encrypted files each copy is sealed on its own with the vault key and tied to its file ID.
- The journal records the position of each copy. The caption is `nx1s {"pack":1}`, which versions before 0.4.3 ignore, and they skip the journal entry as unknown.
- Pictures uploaded by older versions get their previews afterwards from the PC that still has the source files. A pack is deleted with its last file.
- The viewer shows thumbnail, then the 1600 px copy, then the original. Leaving a picture stops its download. If the source file is still on the PC with the same size and time, the original is read from there.

### Folder check

Compares the BLAKE3 hash of every file in a local folder with the vault and confirms that the messages still exist in the channel. It does not download the files again. Missing files can be uploaded from the result.

## 4. Threads and UI

```text
UI thread (Win32 + Direct2D/DirectWrite, or AppKit + Core Graphics/Core Text)
   │ Command                 ▲ Event (woken by PostMessage, or the main dispatch queue)
   ▼                         │
nex-core ── tokio runtime ── nex-telegram ── Telegram
   ├── store     (SQLite)
   └── stream    (HTTP on 127.0.0.1, token-protected, for video playback)
```

- The UI thread never touches the network or decodes images. Its only SQLite access is the path shown in the Details dialog.
- Lists and grids draw only what is visible.
- Keyboard input, per-monitor DPI and light/dark themes are supported. Screen readers are covered below.

## 5. Directory layout

```text
nex-drive/
├── app/                 # Windows and macOS app: window, rendering, theme, screens, WIC, DPAPI
│   └── src/mac/         # what replaces the Win32 modules on macOS
├── crates/
│   ├── nex-core/        # model, store, sync, transfer, crypto, stream, simulated channel
│   ├── nex-telegram/    # grammers, sign-in, session, storage channel
│   ├── nex-docs/        # Office, CSV and text readers; HTML output for the Android previews
│   └── nex-android/     # accounts, sign-in and settings for Android; JSON over JNI
├── android/             # Android app: Kotlin, Jetpack Compose
├── installer/           # Windows installer (NSIS)
├── packaging/macos/     # Info.plist and disk image layout
├── tools/               # release scripts
├── assets/  docs/
```

`nex-core` does not depend on grammers or Win32: it defines the `Remote` and `Hooks` traits, and tests and `--demo` mode use `LocalRemote`.

## 6. Libraries

| Purpose | Choice |
|---|---|
| MTProto | `grammers` 0.12 (MIT/Apache-2.0), with `sqlite-storage` disabled to avoid pulling in libsql |
| SQLite | `rusqlite` bundled, WAL; search uses a column with diacritics removed |
| Win32/D2D | `windows` 0.62 |
| AppKit/Core Graphics | `objc2` 0.6 and its framework crates |
| Async | `tokio`, on the core side only |
| Hashing | `blake3` |

## 7. Encryption

- Master key = Argon2id(password, 64 MiB, 3 iterations). The salt and the check string are stored in plaintext in the journal; the key is stored on the PC with DPAPI, or on macOS like the session.
- Each file has its own key derived from the master key and the file ID. The nonce is the part index, so an ID may only ever be used for one content.
- Still visible to others: the number, size and timing of files. Files uploaded before encryption was turned on stay in plaintext.
- A device without the key stops syncing and never sends plaintext.

## 8. Sharing

Every share is a private channel of its own. Its description contains `nexdrive-share-v1`; the vault's contains `nexdrive-vault-v1`. Before a channel is deleted its description is read again, and anything that is not marked as a share is refused.

**Album**, for Telegram apps:

- Photos are posted as Telegram photos made from the 1600 px previews, or as original files. MP4 and MOV videos are posted as playable videos. Unencrypted files that fit one message are posted by reference, without uploading them again.
- Files are posted in groups of up to 10, with a text message in front of every folder.

**Link**, for NexDrive:

- The link is `https://t.me/+<invite>#nx1k<secret>`, or `#nx1p<secret><check>` with a password. The secret is 32 random bytes; with a password, the share key also depends on Argon2id(password). The check lets the app notice a wrong password.
- Encrypted files are posted by reference. Files that are not encrypted in the vault are encrypted for the share and uploaded.
- A list sealed with the share key comes last: the folder tree, message IDs and one key per file. The vault's master key is never part of a share.
- The recipient joins the channel and gets a second, read-only engine with its own folder. Everything in the list is treated as untrusted input.
- Saving to one's own library posts the files by reference and records their keys in the journal (`fk`), so nothing is downloaded.

Shares are journal entries (`sh`, `sd`), so all devices of an account list them. Only the device that created a share posts its files. `random_id`s are derived from the share and the file, so an interrupted share continues without posting anything twice.

Limits: expiry only blocks new members. Versions before 0.6 skip these journal entries, and a snapshot written by one of them does not contain shares or file keys.

## The Windows app around the core

- **Accounts:** one engine, database and session per account under `accounts/<id>`. All engines run; the UI shows one of them.
- **Closing:** the close button (`SC_CLOSE`) hides the window in the tray. A bare `WM_CLOSE` always quits, which the installer relies on.
- **One copy:** a second launch hands its files to the running copy and exits.
- **Dragging out:** virtual files (`CFSTR_FILECONTENTS`) read straight from Telegram as streams. The data object lives in the multithreaded apartment, so reads do not block the window.
- **Copying:** chats and mail programs only accept real files, so up to 1 GB is first downloaded to the cache and then offered as `CF_HDROP`. A single picture can also be copied as pixels (`CF_DIB`). Folders and larger selections use the virtual files from above, which only Explorer understands.
- **Screen readers:** each frame records its controls; AccessKit exposes them through UI Automation, only while something is listening.
- **Updates:** `update.json` in the latest release names the version and the SHA-256 of the installer and is signed with Ed25519. The public key is `assets/update.pub`.

## The macOS app around the core

The screens, layout, hit testing, keyboard handling and animations are the same code as on Windows (`ui.rs`, `screens.rs`, `sharing.rs`, `docview.rs`, `edit.rs`). `main.rs` picks a file from `app/src/mac/` for each module that talks to the system:

| Module | Windows | macOS |
|---|---|---|
| `gfx` | Direct2D, DirectWrite | Core Graphics, Core Text |
| `win` | Win32 window, tray, toasts, registry | `NSWindow`, menu bar icon, notifications, a LaunchAgent |
| `media` | WIC, shell thumbnails, DPAPI | ImageIO, Quick Look, key file |
| `pdf`, `drag`, `a11y`, `net` | Windows.Data.Pdf, OLE, UI Automation, WinHTTP | CGPDF, `NSFilePromiseProvider`, NSAccessibility, the system's curl |

- **Window:** the system's own red, yellow and green buttons sit on the app's header. Closing hides the window and the Dock icon; the menu bar icon stays. `⌘Q` quits.
- **Fonts:** the system font is slightly wider than Segoe UI, so it is drawn 4% smaller, and text that almost fits is tightened instead of cut.
- **Secrets:** the session and the vault key are encrypted with a random key in `device.key` (readable only by the user) combined with the Mac's hardware UUID. Not the keychain: an app without a Developer ID certificate would ask for permission again after every update.
- **File names:** macOS may hand over decomposed names. They are stored composed, as on Windows, and `.DS_Store` and `._*` files are skipped.
- **Copying from the vault** downloads the files first and then puts them on the clipboard. Dragging out uses file promises, so the download starts when the files are dropped.
- **Updates:** `update-macos.json`, signed with the same key. The app is replaced by the one in the disk image after its hash, bundle ID and signature are checked; if anything fails the old one stays. A release with a disk image but no such manifest only leads to the download page.
- **Release:** `tools/release-macos.sh` builds one app for arm64 and x86_64. It is signed ad hoc and not notarized until there is a Developer ID.

## The Android app around the core

- **Bridge:** four native functions. The UI sends commands as JSON and gets events as JSON; Rust calls back for the keystore, thumbnails and `content://` files.
- **Sign-in:** phone number first. After the code is sent, a button opens the Telegram chat that receives it. Back in NexDrive, text copied after that moment is searched for a code. The QR code is for Telegram on another device.
- **Secrets:** the session and the vault key are encrypted with an AES key from the Android Keystore. Phone backups exclude all app data.
- **Uploads:** picked files are read in place through persisted `content://` permissions. Files shared from other apps are copied to an inbox first, because that permission ends with the app.
- **Permissions:** no access to photos or storage and no permission to install apps. Everything goes through the system's pickers; the only storage permission is for saving to Download on Android 9 and 10.
- **Watched folders:** chosen in the system's folder picker, which leaves a persisted `content://` tree permission. The core asks Kotlin for a listing and compares it with what it uploaded before.
- **In the background:** a foreground service while files move. Photo backup uses two `JobScheduler` jobs that take turns waiting for new photos (scheduling a job again under its own number would stop it while it runs), plus an hourly one.
- **Previews:** `PdfRenderer` for PDF. Other documents become HTML without scripts, shown in a web view that cannot reach the network or the phone's files.
- **Updates:** `update-android.json`, signed with the same Ed25519 key. The browser downloads the APK. Android refuses an APK signed with a different certificate.

## Not done yet

A code signing certificate for Windows (`tools/release.ps1` signs when one is configured), and a Developer ID with notarization for macOS.

## 9. Lessons from Telegram-Drive 4.7.1

Reviewed at commit `a4f21e3`. Its source is GPL-3.0: ideas only, no code was copied.

| Telegram-Drive | NexDrive |
|---|---|
| Users must create their own `api_id` | Included |
| Each folder is a channel, in a flat list with groups | A folder tree inside one vault |
| `SqliteSession`, no encryption layer found | DPAPI |
| Each file downloads sequentially through `iter_download` | Parallel within a file |
| A library of 50,001 files returns only 50,000, marked partial | No hard limit, paginated |
| Resumed uploads are verified by digest | Adopted |
| Flood waits survive a restart | Adopted |
| Write to a temporary file, then publish atomically | Adopted |
| Large files split with a manifest and per-part hashes | Adopted, with our own format |

## 10. Telegram's requirements

- The app name must not contain "Telegram" (except in the form "Unofficial Telegram…") and must not use its logo.
- It must be clear that the app uses the Telegram API, both in the app's About section and on the download page.
- Accounts that sign in through unofficial clients are monitored automatically, and abuse can lead to a ban. Never advertise "unlimited" storage, and always recommend keeping another copy.
- Sources: https://core.telegram.org/api/terms, https://core.telegram.org/api/obtaining_api_id, https://core.telegram.org/api/files, https://core.telegram.org/api/qr-login
