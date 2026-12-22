<p align="center"><img src="assets/nexdrive.png" alt="Logo NexDrive" width="112"></p>
<h1 align="center">NexDrive</h1>
<p align="center"><strong>Biến tài khoản Telegram của bạn thành kho ảnh, video và tài liệu.</strong><br>Cài đặt, quét mã QR, dùng luôn.</p>

<p align="center">
  <a href="https://github.com/tuancris/nex-drive/releases/latest"><img alt="Bản mới nhất" src="https://img.shields.io/github/v/release/tuancris/nex-drive?label=t%E1%BA%A3i%20v%E1%BB%81&color=1f6feb"></a>
  <img alt="Windows 10 và 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-1f6feb">
  <img alt="Viết bằng Rust" src="https://img.shields.io/badge/Rust-Win32%20%2B%20Direct2D-b7410e">
  <a href="LICENSE"><img alt="Giấy phép Apache 2.0" src="https://img.shields.io/badge/license-Apache--2.0-2ea043"></a>
</p>

<p align="center">
  <a href="https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive-Setup.exe"><strong>⬇ Tải NexDrive cho Windows</strong></a>
  · <a href="#bắt-đầu-trong-1-phút">Cách dùng</a>
  · <a href="#câu-hỏi-thường-gặp">Hỏi đáp</a>
  · <a href="#english">English</a>
</p>

![Ảnh trong NexDrive, xếp theo tháng](docs/screenshots/photos.png)

## Bắt đầu trong 1 phút

1. [Tải `NexDrive-Setup.exe`](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive-Setup.exe), mở lên và bấm **Tiến** cho tới khi xong. Không cần quyền quản trị.
2. Trên điện thoại, mở **Telegram › Cài đặt › Thiết bị › Liên kết thiết bị**.
3. Quét mã QR trên màn hình. Xong.

Không cần tạo tài khoản mới và **không cần `api_id` hay `api_hash`**. Nếu không quét được, bạn có thể đăng nhập bằng số điện thoại. Tài khoản bật xác minh hai bước sẽ được hỏi thêm mật khẩu Telegram.

Không muốn cài? Tải [`NexDrive.exe`](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive.exe) và mở thẳng, chỉ một file.

> [!NOTE]
> File chưa được ký số nên Windows SmartScreen có thể cảnh báo. Chọn **Thông tin thêm › Vẫn chạy** nếu bạn tải từ đúng trang này. Mã SHA-256 để đối chiếu nằm trong `SHA256SUMS.txt` ở trang [Releases](https://github.com/tuancris/nex-drive/releases/latest).

## Vì sao là NexDrive

- **Nhẹ.** Một file exe vài MB, vẽ thẳng bằng Win32 và Direct2D, không nhúng trình duyệt. Khoảng 61 MB RAM khi mở kho mẫu 25 file.
- **Riêng tư.** App nói chuyện thẳng với Telegram. NexDrive không có máy chủ và không có tài khoản riêng.
- **Đổi máy không mất cấu trúc.** Cây thư mục cũng nằm trên Telegram. Đăng nhập ở máy khác là kho được dựng lại.

## Tính năng

| | |
|---|---|
| 🗂 **Thư mục thật** | Nhiều cấp, kéo thả, đổi tên, gắn sao, thùng rác có hoàn tác |
| 🖼 **Ảnh và video** | Xếp theo tháng, xem và phóng to trong app; video phát qua trình duyệt mà không cần tải hết |
| 📚 **Bộ sưu tập** | Gom file từ nhiều thư mục mà không nhân đôi dữ liệu |
| ⚡ **Truyền song song** | Một file đi nhiều phần cùng lúc, tạm dừng rồi nối tiếp cả khi đã mở lại app |
| 📦 **File lớn** | Tự chia khi vượt giới hạn của Telegram, tải về thì tự ghép và kiểm tra bằng BLAKE3 |
| 🔄 **Tự sao lưu** | Chọn thư mục trên máy, app đẩy file mới lên trong lúc đang mở |
| 🔐 **Mã hoá đầu cuối** | Tuỳ chọn, cho cả tên và nội dung file mới (Argon2id, XChaCha20-Poly1305) |
| 📱 **Gửi từ điện thoại** | Gửi file vào kênh NexDrive trong Telegram là thấy trên máy tính |
| 🔎 **Tìm không dấu** | Gõ `da lat` vẫn ra `Đà Lạt` |
| 🌗 **Giao diện** | Sáng, tối hoặc theo Windows; tiếng Việt và tiếng Anh |

<table>
  <tr>
    <td><img src="docs/screenshots/files.png" alt="Danh sách file, giao diện sáng"></td>
    <td><img src="docs/screenshots/dark.png" alt="Một thư mục ảnh, giao diện tối"></td>
  </tr>
</table>

## Cách hoạt động

```mermaid
flowchart LR
  A[File trên máy] -->|chia phần, mã hoá nếu bật| B[NexDrive]
  B <-->|kết nối trực tiếp| C[(Kênh riêng tư<br>trong Telegram của bạn)]
  D[Điện thoại] -->|gửi file vào kênh| C
```

NexDrive tạo một kênh riêng tư trong tài khoản của bạn và cất mọi thứ ở đó: file, cùng nhật ký ghi lại cây thư mục. Dữ liệu trên máy chỉ là bản đọc nhanh. **Đừng xoá kênh này**, vì xoá kênh là mất kho.

Chi tiết nằm trong [tài liệu kiến trúc](docs/ARCHITECTURE.md).

## Câu hỏi thường gặp

**Người làm NexDrive có xem được file của tôi không?**
Không. Mỗi người đăng nhập bằng tài khoản của mình và file nằm trong kênh riêng của người đó. NexDrive không có máy chủ để gửi dữ liệu về.

**Telegram có đọc được không?**
Mặc định, file nằm trên máy chủ Telegram như mọi file bạn gửi trong kênh. Nếu cần kín hơn, hãy bật mã hoá đầu cuối trong Cài đặt. Quên mật khẩu mã hoá thì không ai khôi phục được, và file đã tải lên trước khi bật vẫn chưa được mã hoá.

**Phiên đăng nhập lưu ở đâu?**
Trong `%LOCALAPPDATA%\NexDrive`, được mã hoá bằng DPAPI theo tài khoản Windows. Bạn có thể đăng xuất trong app, hoặc thu hồi từ mục Thiết bị của Telegram.

**Tài khoản có bị khoá không?**
Có rủi ro. Telegram theo dõi tài khoản dùng ứng dụng ngoài và có thể khoá nếu thấy lạm dụng. Hãy dùng vừa phải, và luôn giữ thêm một bản sao dữ liệu quan trọng ở nơi khác.

**Có bản macOS hay Linux không?**
Chưa. macOS nằm trong kế hoạch.

## Phím tắt

| Phím | Việc |
|---|---|
| `Ctrl` `F` | Tìm |
| `Ctrl` `U` / `Ctrl` `D` | Tải lên / tải xuống |
| `Ctrl` `Shift` `N` | Thư mục mới |
| `F2` / `Delete` | Đổi tên / đưa vào thùng rác |
| `Enter` hoặc `Space` | Mở |
| `F5` | Đồng bộ ngay |

## Tình trạng

NexDrive đang ở bản thử nghiệm đầu tiên. Hãy bắt đầu với file không quan trọng, và [báo lỗi](https://github.com/tuancris/nex-drive/issues) nếu gặp.

Chưa có: ký số, tự cập nhật, chạy ẩn ở khay hệ thống, nhiều tài khoản, hỗ trợ trình đọc màn hình.

## Dành cho lập trình viên

Cần Windows 10/11 x64, Rust 1.96 trở lên và Visual Studio Build Tools (C++). Muốn đóng gói bộ cài thì thêm NSIS 3.

```powershell
git clone https://github.com/tuancris/nex-drive.git
cd nex-drive
cargo run -p nexdrive -- --demo              # kho mẫu trên máy, không cần Telegram
cargo test                                   # không cần mạng
cargo test -p nex-telegram -- --ignored      # bắt tay thật với máy chủ Telegram
```

| Thư mục | Nội dung |
|---|---|
| `app/` | Cửa sổ, vẽ, giao diện, ảnh thu nhỏ, DPAPI |
| `crates/nex-core/` | Mô hình, SQLite, đồng bộ, truyền file, mã hoá, kênh giả lập |
| `crates/nex-telegram/` | Đăng nhập, phiên, kênh lưu trữ |
| `installer/` | Bộ cài đặt cho Windows (NSIS) |

<details>
<summary><strong>Tự build bản có gắn khoá API</strong></summary>

Khoá API không nằm trong mã nguồn, nên bản bạn tự build sẽ hỏi khoá ở lần mở đầu. Muốn gắn sẵn, tạo khoá của riêng bạn tại [my.telegram.org/apps](https://my.telegram.org/apps) rồi chạy:

```powershell
$env:NEXDRIVE_API_ID = "…"
$env:NEXDRIVE_API_HASH = "…"
powershell -ExecutionPolicy Bypass -File tools\release.ps1   # ra dist\NexDrive-Setup.exe và dist\NexDrive.exe
```

Đừng commit hai giá trị này. Khoá đã gắn vào exe thì người rành kỹ thuật vẫn trích ra được.

</details>

## English

NexDrive is a lightweight native Windows app that turns your own Telegram account into a drive for photos, videos and documents. [Download `NexDrive-Setup.exe`](https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive-Setup.exe), install it, scan the QR code with Telegram on your phone, and you are in. No API key, no extra account, no NexDrive server.

It has nested folders, albums, a photo timeline, resumable parallel transfers, folder backup and optional end-to-end encryption. The interface is available in English from the sign-in screen. This is an early release, so keep another copy of anything important.

## Giấy phép

[Apache License 2.0](LICENSE).

NexDrive là ứng dụng độc lập dùng Telegram API, không thuộc và không được Telegram bảo trợ.
