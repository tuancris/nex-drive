# Kiến trúc NexDrive

Trạng thái: đề xuất, 2026-12-22. Các mục ghi **cần thử** phải qua proof of concept mới được coi là chốt.

## 1. Đăng nhập

- App mang sẵn `api_id`/`api_hash` riêng của NexDrive. Người dùng không phải vào my.telegram.org.
- Mặc định là quét QR. Số điện thoại + mã là đường dự phòng. Có bước mật khẩu 2FA cho cả hai.
- Không có tài khoản NexDrive và không có server của NexDrive. Đăng nhập Telegram xong là vào app.
- `api_id`/`api_hash` nạp lúc build từ biến môi trường, không commit. Nhúng trong exe thì vẫn trích ra được, nên không coi là bí mật tuyệt đối.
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
- Nhiều máy: mỗi thao tác có ID thiết bị + đồng hồ logic. Trùng thì thao tác sau thắng; nội dung khác nhau thì giữ cả hai bản.
- File vượt 4000 × 512 KiB = 2.097.152.000 byte (tài khoản thường) được chia phần. Giới hạn đọc từ config của Telegram, không viết cứng.
- Tên file và cây thư mục nằm dạng rõ trong kênh, trừ khi bật vault mã hoá.

**Cần thử:** độ dài caption thực tế, tốc độ dựng lại từ kênh lớn, hành vi khi hai máy ghi cùng lúc.

## 3. Truyền file

- Tự gọi `upload.getFile` / `upload.saveBigFilePart` để kiểm soát song song, thay vì dùng `iter_download` tuần tự.
- Số request song song tự tăng giảm theo tốc độ và flood wait; có trần cho mỗi file và cho cả tài khoản.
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
   ├── nex-store   (SQLite, một luồng ghi)
   └── nex-media   (thumbnail qua WIC, luồng riêng)
```

- UI thread không chạm mạng, SQLite hay giải mã ảnh.
- Danh sách và lưới chỉ vẽ phần đang nhìn thấy, truy vấn theo trang.
- Điều khiển tự vẽ phải có UI Automation, bàn phím, DPI theo từng màn hình và chế độ sáng/tối.

## 5. Thư mục

```text
nex-drive/
├── app/                 # exe: cửa sổ, vẽ, theme, view
│   └── src/win/
├── crates/
│   ├── nex-core/        # model, lệnh/sự kiện, cây thư mục, bộ lập lịch transfer
│   ├── nex-telegram/    # grammers, đăng nhập, session, định dạng message
│   ├── nex-store/       # SQLite, migration, tìm kiếm FTS5
│   └── nex-media/       # thumbnail, preview, cache có giới hạn
├── assets/  docs/  packaging/
```

Bốn crate thay cho mười ba của bản phác thảo; tách thêm khi có lý do. Bỏ C ABI, vì UI cũng là Rust và macOS gọi AppKit được qua `objc2`. `nex-core` không phụ thuộc grammers: nó định nghĩa trait, `nex-telegram` cài đặt, test dùng bản giả.

## 6. Thư viện

| Việc | Chọn |
|---|---|
| MTProto | `grammers` 0.12 (MIT/Apache-2.0), tắt `sqlite-storage` để không kéo thêm libsql |
| SQLite | `rusqlite` bundled, WAL, FTS5 |
| Win32/D2D | `windows` 0.62 |
| Async | `tokio`, chỉ ở phía core |
| Hash | `blake3` |

## 7. Thứ tự làm

1. **PoC dòng lệnh:** QR + 2FA, tạo vault, upload/download file lớn, ngắt giữa chừng rồi nối tiếp, xoá DB rồi dựng lại từ kênh.
2. **Lõi:** schema, journal/snapshot, hàng đợi transfer, Telegram giả để test.
3. **UI:** đăng nhập, lưới ảnh, danh sách, kéo thả, khay transfer, tìm kiếm.
4. **Bộ sưu tập:** album, tag, timeline, xem ảnh/video, thùng rác.
5. **Sau đó:** backup thư mục, vault mã hoá, nhiều tài khoản, macOS.

Chỉ sang bước 2 khi bước 1 chạy được với tài khoản thử nghiệm.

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
