# Kiến trúc NexDrive

Trạng thái: đã viết theo thiết kế này, 2026-12-22. Đã đăng nhập được bằng tài khoản Telegram thật. Các mục ghi **cần thử** thì chưa được kiểm chứng.

## 1. Đăng nhập

- App mang sẵn `api_id`/`api_hash` riêng của NexDrive. Người dùng không phải vào my.telegram.org.
- Mặc định là quét QR. Số điện thoại + mã là đường dự phòng. Có bước mật khẩu 2FA cho cả hai.
- Không có tài khoản NexDrive và không có server của NexDrive. Đăng nhập Telegram xong là vào app.
- `api_id`/`api_hash` nạp lúc build từ biến môi trường (`tools/release.ps1`), không commit. Nhúng trong exe thì vẫn trích ra được, nên không coi là bí mật tuyệt đối.
- Session tự cài qua trait `Session` của grammers, mã hoá bằng DPAPI theo user Windows. Không dùng `SqliteSession` có sẵn.
- QR hết hạn sau khoảng 30 giây: tự làm mới, xử lý chuyển DC và `SESSION_PASSWORD_NEEDED`.

## 2. Mô hình lưu trữ

Một vault = một kênh riêng tư. Thư mục là dữ liệu của NexDrive, không phải kênh Telegram.

Trong kênh có ba loại message:

| Loại | Nội dung |
|---|---|
| Object | File, kèm caption nhỏ: phiên bản định dạng, UUID, tên gốc, UUID thư mục lúc upload, thứ tự phần |
| Journal | Lô thao tác chỉ ghi thêm: tạo/đổi tên/di chuyển/gắn sao/xoá |
| Snapshot | Bản nén toàn bộ cây thư mục, ghi định kỳ để khỏi đọc lại journal từ đầu |

- SQLite trên máy là bản chiếu để đọc nhanh. Mất máy thì đọc snapshot mới nhất, rồi phát lại journal.
- Mất cả snapshot lẫn journal thì quét caption vẫn lấy lại được file, tên và thư mục ban đầu.
- Di chuyển 1.000 file là một lô journal, không forward hay upload lại.
- Nhiều máy: thứ tự message ID trong kênh là thứ tự chung, thao tác sau thắng, nên không cần đồng hồ logic. Thao tác chưa gửi được phủ lại sau mỗi lần kéo. Hai máy tạo vòng lặp thư mục thì dựng lại từ kênh.
- Tiền tố message: `nx1j` nhật ký, `nx1f` file, `nx1s` snapshot (mỗi 500 message), `nx1e` là lớp mã hoá bọc ngoài.
- File không có tiền tố, do người dùng gửi từ app Telegram, được nhận vào thư mục gốc với ID suy ra từ message ID.
- File vượt 4000 × 512 KiB = 2.097.152.000 byte (tài khoản thường) được chia phần. Tài khoản Premium dùng 8000 phần.
- Tên file và cây thư mục nằm dạng rõ trong kênh, trừ khi bật vault mã hoá.

**Cần thử:** độ dài caption thực tế, tốc độ dựng lại từ kênh lớn, hành vi khi hai máy ghi cùng lúc.

## 3. Truyền file

- Tự gọi `upload.getFile` / `upload.saveBigFilePart` để kiểm soát song song, thay vì dùng `iter_download` tuần tự.
- Tối đa 3 file, mỗi file 8 phần, qua 3 kết nối dùng chung auth key. Trần chung 8 request, giảm nửa khi gặp flood wait, tăng dần tới 12.
- Lưu bitmap các phần đã xong vào SQLite. Telegram chỉ giữ phần dở từ vài phút tới vài giờ, nên quá hạn thì upload lại từ đầu.
- Khi nối tiếp phải kiểm tra file nguồn chưa đổi.
- Tải vào file tạm, kiểm tra kích thước + BLAKE3 rồi mới đổi tên.
- Flood wait được lưu lại và vẫn có hiệu lực sau khi mở lại app.
- Media reference hết hạn thì lấy lại từ message ID.

## 4. Luồng và giao diện

```text
UI thread (Win32 + Direct2D/DirectWrite)
   │ Command                 ▲ Event (PostMessage đánh thức)
   ▼                         │
nex-core ── tokio runtime ── nex-telegram ── Telegram
   ├── store     (SQLite)
   └── stream    (HTTP trên 127.0.0.1, có token, để phát video)
```

- UI thread không chạm mạng hay giải mã ảnh. Ngoại lệ duy nhất với SQLite: đường dẫn trong hộp Chi tiết.
- Danh sách và lưới chỉ vẽ phần đang nhìn thấy.
- Có bàn phím, DPI theo từng màn hình và sáng/tối. **Chưa có UI Automation**, nên trình đọc màn hình chưa dùng được.

## 5. Thư mục

```text
nex-drive/
├── app/                 # exe: cửa sổ, vẽ, theme, màn hình, WIC, DPAPI
├── crates/
│   ├── nex-core/        # model, store, sync, transfer, crypto, stream, kênh giả lập
│   └── nex-telegram/    # grammers, đăng nhập, session, kênh lưu trữ
├── assets/  docs/
```

Hai crate cộng app. `nex-core` không phụ thuộc grammers hay Win32: nó định nghĩa trait `Remote` và `Hooks`; test và chế độ `--demo` dùng `LocalRemote`.

## 6. Thư viện

| Việc | Chọn |
|---|---|
| MTProto | `grammers` 0.12 (MIT/Apache-2.0), tắt `sqlite-storage` để không kéo thêm libsql |
| SQLite | `rusqlite` bundled, WAL; tìm bằng cột đã bỏ dấu |
| Win32/D2D | `windows` 0.62 |
| Async | `tokio`, chỉ ở phía core |
| Hash | `blake3` |

## 7. Mã hoá

- Khoá chính = Argon2id(mật khẩu, 64 MiB, 3 vòng). Muối và chuỗi kiểm tra nằm trong nhật ký dạng rõ; khoá lưu trên máy bằng DPAPI.
- Mỗi file một khoá sinh từ khoá chính và ID file. Nonce là số thứ tự phần, nên một ID chỉ được dùng cho đúng một nội dung.
- Lộ ra ngoài: số lượng, dung lượng và thời điểm file. File tải lên trước khi bật vẫn ở dạng rõ.
- Máy thiếu khoá thì dừng đồng bộ, không gửi dạng rõ.

## Chưa làm

UI Automation, nhiều tài khoản cùng lúc, bộ cài và ký số, tự cập nhật, chạy ẩn ở khay hệ thống, kéo file từ app ra Explorer, macOS.

## 8. Bài học từ Telegram-Drive 4.7.1

Xem ở commit `a4f21e3`. Mã nguồn GPL-3.0: chỉ học ý tưởng, không chép code.

| Họ làm | NexDrive |
|---|---|
| Bắt người dùng tự tạo `api_id` | Mang sẵn |
| Mỗi thư mục là một kênh, danh sách phẳng có nhóm | Cây thư mục trong một vault |
| `SqliteSession` không thấy lớp mã hoá | DPAPI |
| Tải từng file tuần tự qua `iter_download` | Song song trong một file |
| Kho 50.001 file chỉ trả về 50.000, đánh dấu partial | Không đặt trần cứng, phân trang |
| Upload nối tiếp có kiểm tra digest | Học theo |
| Flood wait sống qua khởi động lại | Học theo |
| Ghi file tạm rồi publish nguyên tử | Học theo |
| Chia file lớn kèm manifest và hash từng phần | Học theo, định dạng riêng |

## 9. Ràng buộc của Telegram

- Tên app không được chứa "Telegram" (trừ dạng "Unofficial Telegram…") và không dùng logo của họ.
- Phải nói rõ app dùng Telegram API, ở phần giới thiệu trong app và trang tải.
- Tài khoản đăng nhập qua client không chính thức bị theo dõi tự động; lạm dụng có thể bị khoá. Không quảng cáo "không giới hạn", luôn khuyên giữ bản sao khác.
- Nguồn: https://core.telegram.org/api/terms, https://core.telegram.org/api/obtaining_api_id, https://core.telegram.org/api/files, https://core.telegram.org/api/qr-login
