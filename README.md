# PoliteSentence

Viết tin nhắn trong Teams, Slack, Outlook hay bất kỳ app Windows nào, bấm **Ctrl+Shift+Y**, rồi chọn một phiên bản lịch sự hơn do Claude gợi ý. Câu bạn chọn sẽ thay vào ô chat.

*Write a message in any Windows app, press Ctrl+Shift+Y, and pick a more polite version suggested by Claude.*

| Thư mục | Nội dung |
|---|---|
| [`windows/`](windows) | App Windows viết bằng Rust: một file `.exe` (~430 KB) chạy ở khay hệ thống, không cần cài thêm gì |
| [`browser-extension/`](browser-extension) | Extension Chrome/Edge cho Teams/Slack bản web |
| [`ios/`](ios) | Phím tắt "Polite" cho iPhone (app Phím tắt/Shortcuts): bôi đen → Chia sẻ → chọn câu lịch sự |

## Cài đặt app Windows

1. Tải `PoliteSentence.exe` từ mục **Releases** (hoặc artifact của GitHub Actions), để vào một thư mục cố định.
2. Chạy file. SmartScreen có thể cảnh báo vì file chưa ký số: bấm **More info → Run anyway**.
3. Dán **Claude API key** (lấy ở https://console.anthropic.com/settings/keys) vào cửa sổ Cài đặt, bấm **Lưu**.
4. Tick **Chạy cùng Windows** nếu muốn app tự bật cùng máy.

## Cách dùng

- Click vào ô chat, viết xong bấm **Ctrl+Shift+Y**. Có bôi đen thì chỉ đoạn đó được viết lại, không bôi đen thì cả ô chat.
- Chọn bằng phím **1–5** hoặc click. **R**: gợi ý khác. **Esc**: giữ nguyên. Mũi tên + Enter cũng dùng được.
- Gợi ý giữ nguyên ngôn ngữ bạn viết.
- Click phải biểu tượng ở khay hệ thống để đổi mô hình (Opus 5.5 / Sonnet 5.5 / Haiku 5.5), giọng văn, số gợi ý, phím tắt.

## Cách hoạt động

- App gửi Ctrl+C (nếu không có chữ được chọn thì Ctrl+A rồi Ctrl+C) để lấy chữ, gọi Claude API qua WinHTTP (dùng proxy của Windows), rồi dán (Ctrl+V) câu bạn chọn. Chữ trong clipboard được trả lại sau đó.
- Chữ chỉ được gửi đi khi bạn bấm phím tắt.
- API key được mã hoá bằng DPAPI và lưu ở `%APPDATA%\PoliteSentence\config.json`. Log chẩn đoán ở `%APPDATA%\PoliteSentence\log.txt`.
- App không dán được vào app đang chạy bằng quyền Administrator (Windows chặn), trừ khi PoliteSentence cũng chạy bằng quyền Administrator.

## Build

Trên Windows:

```
cd windows
cargo build --release
```

Cross-compile từ Linux:

```
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64
cd windows
cargo build --release --target x86_64-pc-windows-gnu
```

Mỗi lần push lên `main`, GitHub Actions sẽ build `.exe`. Khi đẩy một tag `v*`, file `.exe` được đính kèm vào Release.

## Extension trình duyệt

Mở `chrome://extensions` (hoặc `edge://extensions`), bật **Developer mode**, chọn **Load unpacked** rồi trỏ tới thư mục `browser-extension`. Click biểu tượng extension để dán API key. Trong ô chat sẽ có nút ✨, hoặc bấm Ctrl+Shift+Y.
