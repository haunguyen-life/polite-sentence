# PoliteSentence cho iPhone (Phím tắt "Polite")

Bôi đen câu bạn vừa viết, bấm **Chia sẻ → Polite** (hoặc copy câu rồi chạy "Polite"). Claude gợi ý 3 câu lịch sự hơn, bạn chọn một câu, câu đó được copy sẵn để dán vào Teams/Slack.

Phím tắt dùng app **Phím tắt (Shortcuts)** có sẵn trên iPhone, không cần cài app nào khác. Bạn cần một **Claude API key** (lấy ở https://console.anthropic.com/settings/keys), giống app Windows.

> Apple không cho nhập file phím tắt chưa ký từ ngoài vào iPhone, nên bạn tự tạo theo các bước dưới đây (khoảng 10 phút, làm một lần). Tên hành động ghi cả tiếng Việt và tiếng Anh, tuỳ ngôn ngữ máy bạn.

## Chuẩn bị

Mở file [`system-prompt.txt`](system-prompt.txt) trên iPhone (trên GitHub bấm **Raw**), bôi đen toàn bộ và **Sao chép**. Đây là đoạn hướng dẫn cho Claude, bạn sẽ dán vào bước 3.

## Tạo phím tắt

Mở app **Phím tắt** → tab **Phím tắt** → nút **+**. Đặt tên phím tắt là **Polite** (bấm vào tên ở trên cùng → Đổi tên).

Thêm lần lượt các hành động (ô tìm kiếm ở dưới cùng "Tìm kiếm tác vụ / Search for actions"):

**Bước 0: Nhận chữ từ Chia sẻ**
- Bấm nút **ⓘ** (hoặc mũi tên cạnh tên) → bật **Hiển thị trong Bảng chia sẻ / Show in Share Sheet**.
- Ở trên cùng xuất hiện khối "Nhận **Mọi thứ** từ **Bảng chia sẻ**". Bấm **Mọi thứ** → bỏ chọn hết, chỉ để **Văn bản / Text**.
- Trong khối đó, mục "Nếu không có đầu vào / If there's no input" chọn **Lấy bảng nhớ tạm / Get Clipboard**. (Nhờ vậy chạy từ màn hình chính thì nó lấy câu bạn vừa copy.)

**Bước 1: API key**
1. **Văn bản / Text**: dán API key của bạn (`sk-ant-...`).
2. **Đặt biến / Set Variable**: tên biến `ApiKey`, giá trị là *Văn bản* ở trên.

**Bước 2: Hướng dẫn cho Claude**
3. **Văn bản / Text**: dán đoạn đã copy từ `system-prompt.txt`.
4. **Đặt biến / Set Variable**: tên biến `HuongDan`.

**Bước 3: Gọi Claude**
5. **Lấy nội dung của URL / Get Contents of URL**
   - URL: `https://api.anthropic.com/v1/messages`
   - Bấm mũi tên **>** để mở rộng:
   - **Phương thức / Method**: `POST`
   - **Tiêu đề / Headers** (bấm "Thêm tiêu đề mới" 3 lần):
     | Khoá | Giá trị |
     |---|---|
     | `x-api-key` | biến **ApiKey** (giữ ngón tay ở ô giá trị → chọn biến) |
     | `anthropic-version` | `2026-10-21` |
     | `content-type` | `application/json` |
   - **Nội dung yêu cầu / Request Body**: `JSON`, thêm các trường:
     | Khoá | Kiểu | Giá trị |
     |---|---|---|
     | `model` | Văn bản | `claude-opus-5-5` |
     | `max_tokens` | Số | `2000` |
     | `system` | Văn bản | biến **HuongDan** |
     | `output_config` | Từ điển | bên trong thêm 1 khoá: `effort` (Văn bản) = `low` |
     | `messages` | Mảng | bên trong thêm 1 mục kiểu **Từ điển**, có 2 khoá: `role` (Văn bản) = `user` và `content` (Văn bản) = **Đầu vào phím tắt / Shortcut Input** |

**Bước 4: Lấy các câu gợi ý**
6. **Lấy giá trị từ điển / Get Dictionary Value**: Lấy **Giá trị** cho khoá `content` trong **Nội dung của URL**.
7. **Nếu / If**: *Giá trị từ điển* **không có giá trị nào / does not have any value**
   - bên trong Nếu: **Hiển thị cảnh báo / Show Alert** với nội dung: `Lỗi: ` rồi chèn biến **Nội dung của URL**. Tắt "Hiển thị nút Huỷ".
   - tiếp theo, vẫn bên trong Nếu: **Dừng phím tắt này / Stop This Shortcut**.
   - Xoá phần **Nếu không / Otherwise** cho gọn (hoặc để trống).
8. **Lấy mục từ danh sách / Get Item from List**: **Mục cuối cùng / Last Item** từ *Giá trị từ điển* (của bước 6). *(Phải là mục cuối, vì mục đầu có thể là phần "suy nghĩ" rỗng của Claude.)*
9. **Lấy giá trị từ điển / Get Dictionary Value**: Lấy **Giá trị** cho khoá `text` trong **Mục từ danh sách**.
10. **Tách văn bản / Split Text**: tách *Giá trị từ điển* (bước 9) theo **Tuỳ chỉnh / Custom**, nhập `|||`.
11. **Chọn từ danh sách / Choose from List**: từ **Văn bản đã tách / Split Text**, lời nhắc: `Chọn câu lịch sự`.
12. **Sao chép vào bảng nhớ tạm / Copy to Clipboard**: **Mục đã chọn / Chosen Item**.
13. **Hiển thị thông báo / Show Notification**: `Đã copy, dán vào ô chat nhé`.

Bấm **Xong**.

## Cách dùng

- **Trong Teams/Slack:** viết câu, giữ ngón tay để bôi đen → **Chia sẻ… / Share…** → **Polite**. Chọn câu → giữ ngón tay trong ô chat → **Dán**. (Lần đầu, cuộn xuống cuối Bảng chia sẻ → **Sửa tác vụ** để ghim "Polite" lên đầu.)
- **Nếu app không có nút Chia sẻ khi bôi đen:** bôi đen → **Sao chép**, rồi chạy "Polite" từ màn hình chính, widget, Siri ("Polite"), hoặc **Chạm vào mặt lưng** (Cài đặt → Trợ năng → Cảm ứng → Chạm vào mặt lưng → Chạm hai lần → Polite) cho nhanh.
- Lần chạy đầu iPhone hỏi *"Cho phép Polite kết nối với api.anthropic.com?"* → **Luôn cho phép**.

## Tuỳ chỉnh

- **Nhanh hơn, rẻ hơn:** đổi `model` thành `claude-haiku-5-5` (hoặc `claude-sonnet-5-5`).
- **Giọng văn khác:** trong đoạn hướng dẫn (bước 3), sửa dòng `Tone: ...`, ví dụ `formal and respectful, suitable for managers, clients or partners`.
- **Số gợi ý:** sửa `exactly 3` và `the 3 rewrites` trong đoạn hướng dẫn.

## Lưu ý

- API key nằm trong phím tắt. **Đừng chia sẻ phím tắt** cho người khác (iCloud link sẽ chứa key). Nếu lỡ chia sẻ, xoá key ở console.anthropic.com và tạo key mới.
- Chữ chỉ được gửi đến Claude khi bạn chạy phím tắt.
- Báo lỗi `authentication_error` → key sai. `rate_limit_error` hoặc `overloaded_error` → đợi vài giây rồi thử lại.
