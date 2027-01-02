# Danh sách đầy đủ lệnh & phím tắt của RustShot

> **Ngôn ngữ / Language:** **Tiếng Việt** | [English](command.en.md)

Tài liệu tổng hợp toàn bộ hệ thống lệnh CLI tối ưu của `RustShot` (định nghĩa tại `crates/shot-app/src/cli.rs`), cùng 36 phím tắt trong giao diện chụp (`crates/shot-core/src/shortcuts.rs`).

---

## 1. Cú pháp tổng quát

```text
RustShot [HÀNH_ĐỘNG] [TÙY_CHỌN]
```

- Khi chạy **không có tham số** (`RustShot`): chạy theo `default_mode` trong `rustshot.ini` (mặc định là `-s region`).
- Toàn bộ lệnh đều dùng tiền tố **`--`** hoặc **`-`** và mỗi cờ nhận **tối đa 1 giá trị**.

---

## 2. Nhóm A — Hành động chính *(chọn 1)*

| Cờ ngắn | Cờ dài | Tham số | Mô tả |
| :--- | :--- | :--- | :--- |
| `-s` | `--screenshot` | `region \| full \| window \| screen` | Chụp ảnh: `region` (chọn vùng tương tác), `full` (toàn màn hình ảo; cũng nhận `fullscreen`), `window` (cửa sổ đang mở), `screen` (1 màn hình theo `-m`). |
| `-g` | `--gui` | — | Mở thanh chọn chế độ chụp nhanh (`Region` / `Fullscreen` / `Window`). |
| — | `--record` | `[mp4 \| gif]` | Chọn vùng và vào thẳng chế độ **Quay màn hình** (mặc định `mp4`, hoặc nhận theo đuôi `-o`). Hỗ trợ đầy đủ nhóm cờ Quay & Hiệu ứng chuột (mục 3B). |
| — | `--scroll` | — | Chọn vùng và vào thẳng chế độ **Chụp cuộn trang dài**. Kết hợp `--last` để chụp ngay vùng chọn gần nhất. |
| — | `--ocr` | `[copy \| preview \| stdout]` | Chọn vùng và chạy ngay **Quét chữ OCR**: `copy` (mặc định — copy Clipboard + in stdout), `preview` (mở cửa sổ xem & sửa), hoặc `stdout` (xuất văn bản thuần ra stdout hoặc `-o <file.txt>`). |
| — | `--pin` | `[file.png]` | Ghim ảnh PNG có sẵn lên màn hình (`--pin file.png`), hoặc dùng như cờ bổ trợ đi kèm `-s` / `--scroll` để ghim ngay ảnh vừa chụp. |
| — | `--settings` | `[general \| shortcut]` | Mở cửa sổ **Cài đặt** (`--settings` hoặc `--settings general`), hoặc mở cửa sổ **36 Phím tắt** (`--settings shortcut`). |
| — | `--config` | `list \| get <k> \| set <k=v> \| reset` | Đọc/ghi trực tiếp toàn bộ cấu hình & 36 phím tắt trong `rustshot.ini` không cần mở GUI (hỗ trợ script/automation). |
| — | `--ai` | `status \| install \| remove` | Quản lý ONNX Runtime và bộ mô hình **AI OCR** (xem mục 4). |

---

## 3. Nhóm B — Tùy chọn chia theo chức năng

### 3A. Đầu ra, Chụp ảnh & Tách nền *(dùng chung)*

| Cờ ngắn | Cờ dài | Tham số | Mô tả |
| :--- | :--- | :--- | :--- |
| `-o` | `--output` | `<file>` | Đường dẫn tệp đầu ra (`.png`, `.mp4`, `.gif`, hoặc `.txt` cho `--ocr`). |
| `-m` | `--monitor` | `<index>` | Chỉ số màn hình từ `0` (`0`, `1`, ...) cho `-s screen` (dùng độc lập cũng tự hiểu là chụp màn hình đó). |
| `-c` | `--clipboard` | — | Sao chép ảnh PNG (hoặc đường dẫn video khi `--record`) vào Clipboard hệ thống. |
| `-r` | `--raw` | — | Xuất dữ liệu byte PNG thô ra `stdout` (dùng cho pipe / script). |
| — | `--upload` | — | Tải ảnh chụp thẳng lên Imgur, tự copy URL vào Clipboard và in URL ra `stdout`. |
| — | `--open` | — | Mở ảnh/video sau khi lưu bằng ứng dụng mặc định của hệ điều hành. |
| `-d` | `--delay` | `<ms>` | Trễ trước khi chụp tính theo mili-giây (ví dụ `2000` = 2 giây). |
| — | `--auto` | — | Tự động lưu (hoặc sao chép nếu có `-c`) ngay khi thả chuột chọn vùng. |
| — | `--last` | — | Khôi phục khung vùng chọn của lần chụp gần nhất. |
| — | `--bg-remove` | `off \| transparent \| white` | Bật tách nền: tắt (`off`), nền trong suốt (`transparent`), hoặc nền trắng (`white`). |
| — | `--bg-algo` | `rgb \| cbcr \| v3` | Chọn thuật toán tách nền: `rgb` (RGB Soft Threshold), `cbcr` (CbCr Chroma Key), `v3` (Multi-Cue V3). |
| — | `--bg-tol` | `8..120` | Độ nhạy màu khi tách nền (mặc định `32`). |
| — | `--profile` | `lite \| standard \| multilingual` | Chọn gói mô hình AI OCR khi dùng với `--ai install`. |
| `-l` | `--lang` | `en \| vi` | Ghi đè ngôn ngữ giao diện (`en`: Tiếng Anh, `vi`: Tiếng Việt). |
| `-v` | `--version` | — | Hiển thị phiên bản ứng dụng (`RustShot 0.1.0`). |
| `-h` | `--help` | — | Hiển thị hướng dẫn sử dụng theo ngôn ngữ hiện tại. |

### 3B. Quay màn hình & Hiệu ứng chuột (`--record`)

| Cờ dài | Tham số | Mô tả |
| :--- | :--- | :--- |
| `--fps` | `5..60` | Khung hình/giây mục tiêu khi quay (mặc định: MP4 = `30`, GIF = `12`). |
| `--audio` / `--no-audio` | — | Bật hoặc tắt thu âm thanh máy tính (system audio loopback; mặc định: tắt). |
| `--mic` / `--no-mic` | — | Bật hoặc tắt thu micro khi quay (mặc định: tắt). |
| `--fx` | `spotlight,cursor,ripple,hud,sound,magnifier \| all \| none` | Bật sẵn danh sách hiệu ứng chuột (phân tách bằng dấu phẩy), `all` (bật cả 6) hoặc `none` (tắt hết). |
| `--cursor-shape` | `arrow \| hand` | Chọn kiểu con trỏ to (`arrow`: mũi tên, `hand`: bàn tay chỉ). |
| `--cursor-color` | `0..5` | Chọn màu con trỏ to theo chỉ số preset (`0..5`). |
| `--draw` | — | Mở sẵn thanh công cụ vẽ trực tiếp ngay khi bắt đầu phiên quay. |

### 3C. Công cụ vẽ khởi đầu (`-s region` / `--record --draw`)

| Cờ dài | Tham số | Mô tả |
| :--- | :--- | :--- |
| `--tool` | `pencil \| line \| arrow \| dimension \| marker \| rect \| rect-filled \| circle \| circle-filled \| blur \| counter \| text \| eraser` | Chọn sẵn công cụ vẽ ngay khi mở giao diện. |
| `--color` | `#RRGGBB` | Đặt màu vẽ khởi đầu (ví dụ `#FF3300` hoặc `FF3300`). |
| `--size` | `1..96` | Đặt độ dày nét (`1..24`), cỡ chữ (`10..96`), hoặc bán kính cục tẩy (`4..48`). |
| `--stroke` | `solid \| dashed \| dotted \| dashdot` | Đặt kiểu nét vẽ khởi đầu (`Liền`, `Đứt`, `Chấm`, `Gạch-chấm`). |
| `--caption-pos` | `top \| mid \| bot \| start \| end` | Đặt vị trí mặc định của chữ chú thích trên hình vẽ. |

---

## 4. Quản lý AI OCR (`RustShot --ai`) & Cấu hình (`RustShot --config`)

Toàn bộ mô hình OCR được lưu trong thư mục **`models/ocr/`** cạnh file thực thi `RustShot.exe` / `RustShot` (thư viện `onnxruntime` nằm ở `models/`).

| Lệnh | Mô tả |
| :--- | :--- |
| `RustShot --ai status` | Kiểm tra trạng thái ONNX Runtime và các tệp mô hình OCR trong `models/ocr/`. |
| `RustShot --ai install` | Tải ONNX Runtime và gói mô hình OCR theo `profile` cấu hình trong `rustshot.ini`. |
| `RustShot --ai install --profile lite` | Tải gói **Lite** (nhẹ, ưu tiên tốc độ trên CPU). |
| `RustShot --ai install --profile standard` | Tải gói **Standard** (cân bằng tốc độ và độ chính xác). |
| `RustShot --ai install --profile multilingual` | Tải gói **Multilingual** (đa ngôn ngữ / tiếng Việt mở rộng). |
| `RustShot --ai remove` | Gỡ bỏ các tệp mô hình AI đã tải để giải phóng dung lượng. |
| `RustShot --config list` | In toàn bộ nội dung `rustshot.ini` hiện tại ra `stdout`. |
| `RustShot --config get <key>` | Đọc giá trị 1 khóa cấu hình hoặc 1 phím tắt (vd: `language`, `save_dir`, `key_ocr`). |
| `RustShot --config set <key=val>` | Ghi đè 1 khóa cấu hình hoặc 1 phím tắt và lưu ngay vào `rustshot.ini`. |
| `RustShot --config reset` | Đặt lại toàn bộ `rustshot.ini` về giá trị mặc định. |

---

## 5. Ví dụ sử dụng thực tế

```powershell
# Chụp vùng tương tác (mặc định) hoặc chọn sẵn công cụ vẽ, màu, nét đứt
RustShot
RustShot -s region --tool arrow --color "#FF3300" --size 5 --stroke dashed --caption-pos mid

# Chụp vùng tiếng Việt, khôi phục vùng chọn cũ, tách nền trong suốt và lưu nhanh
RustShot -s region -l vi --last --auto --bg-remove transparent --bg-algo v3 --bg-tol 36 -o cut.png

# Chụp toàn màn hình sau 2 giây, copy Clipboard và tải thẳng lên Imgur
RustShot -s full -d 2000 -c --upload

# Chụp cửa sổ đang mở rồi ghim luôn lên màn hình (hoặc ghim 1 file PNG có sẵn)
RustShot -s window --pin
RustShot --pin .\diagram.png

# Chụp màn hình thứ 2 (index 1) và xuất PNG thô ra stdout
RustShot -s screen -m 1 -r > monitor2.png

# Quay màn hình MP4 60fps có âm thanh + mic + hiệu ứng chuột + bật sẵn thanh vẽ
RustShot --record mp4 --fps 60 --audio --mic --fx spotlight,ripple,hud --draw --tool arrow -o demo.mp4
RustShot --record gif --fps 15 --fx cursor --cursor-shape hand --cursor-color 2 -o clip.gif

# Chụp cuộn trang dài & Quét chữ OCR (copy / preview / xuất thẳng ra file)
RustShot --scroll -o page.png
RustShot --ocr copy
RustShot --ocr preview
RustShot --ocr stdout -o extracted.txt

# Script cấu hình & phím tắt không cần mở GUI
RustShot --config list
RustShot --config get language
RustShot --config set language=vi
RustShot --config set key_ocr=Ctrl+Shift+O
RustShot --config reset

# Mở Cài đặt chung, Cài đặt 36 phím tắt & Quản lý AI OCR
RustShot --settings -l vi
RustShot --settings shortcut
RustShot --ai status
RustShot --ai install --profile standard
```

---

## 6. Toàn bộ 36 phím tắt tùy chỉnh (`RustShot --settings shortcut`)

Tất cả 36 phím tắt dưới đây đều có thể đổi trực tiếp trong giao diện `RustShot --settings shortcut` và được lưu tại mục `[Shortcuts]` trong `rustshot.ini`.

### Cột 1 — Chụp màn hình, Xuất file, Quay & Lịch sử

| Phím mặc định | Khóa INI | Chức năng |
| :--- | :--- | :--- |
| `PrintScreen` | `hotkey_region` | Chụp vùng chọn |
| `Ctrl+PrintScreen` | `hotkey_fullscreen` | Chụp toàn màn hình |
| `Alt+PrintScreen` | `hotkey_window` | Chụp cửa sổ đang hoạt động |
| `Ctrl+S` | `key_save` | Lưu nhanh PNG |
| `Ctrl+Shift+S` | `key_save_as` | Lưu thành... (Save As) |
| `Ctrl+C` | `key_copy` | Sao chép vào Clipboard |
| `Ctrl+P` | `key_pin` | Ghim ảnh lên màn hình (Pin) |
| `Ctrl+U` | `key_upload` | Tải ảnh lên Imgur |
| `Ctrl+O` | `key_open` | Mở bằng ứng dụng ngoài |
| `Ctrl+Shift+R` | `key_record` | Quay màn hình vùng chọn (MP4 / GIF) |
| `Ctrl+L` | `key_scroll` | Chụp cuộn trang dài (Scrolling Capture) |
| `Ctrl+A` | `key_select_all` | Chọn toàn bộ màn hình |
| `Ctrl+Z` | `key_undo` | Hoàn tác (Undo) |
| `Ctrl+Shift+Z` | `key_redo` | Làm lại (Redo) |
| `K` | `key_color_picker` | Mở bảng chọn màu & thuộc tính của công cụ đang dùng |
| `Ctrl+B` | `key_remove_bg` | Tách nền (trong suốt / nền trắng) |
| `1` | `key_tool_pencil` | Công cụ: Bút chì |
| `2` | `key_tool_line` | Công cụ: Đường thẳng |

### Cột 2 — Công cụ vẽ, Chỉnh sửa hình, Kiểu nét & OCR

| Phím mặc định | Khóa INI | Chức năng |
| :--- | :--- | :--- |
| `3` | `key_tool_arrow` | Công cụ: Mũi tên |
| `4` | `key_tool_dimension` | Công cụ: Mũi tên đo kích thước |
| `5` | `key_tool_marker` | Công cụ: Bút dạ quang (Highlighter) |
| `6` | `key_tool_rect` | Công cụ: Hình chữ nhật viền |
| `7` | `key_tool_rect_filled` | Công cụ: Hình chữ nhật đặc |
| `8` | `key_tool_circle` | Công cụ: Hình tròn / Elip viền |
| `9` | `key_tool_circle_filled` | Công cụ: Hình tròn / Elip đặc |
| `0` | `key_tool_counter` | Công cụ: Đánh số thứ tự (Counter) |
| `B` | `key_tool_blur` | Công cụ: Làm mờ / Che thông tin nhạy cảm |
| `T` | `key_tool_text` | Công cụ: Nhập văn bản (Text) |
| `E` | `key_tool_eraser` | Công cụ: Cục tẩy (xóa từng phần nét vẽ / xóa hình) |
| `R` *(+ `Shift+R`)* | `key_rotate` | Xoay hình đang chọn `+15°` / `-15°` (chữ chú thích xoay theo) |
| `Delete` | `key_delete` | Xóa hình đang chọn (xóa kèm chữ chú thích gắn trên hình) |
| `G` | `key_eyedropper` | Hút màu trực tiếp từ màn hình (Eyedropper) |
| `Ctrl+E` | `key_ocr` | Quét chữ OCR (`Ctrl+Shift+E`: mở cửa sổ xem & sửa kết quả) |
| `D` | `key_stroke_style` | Đổi kiểu nét vẽ (`Liền → Đứt → Chấm → Gạch–chấm`) |
| `P` | `key_caption_pos` | Đổi vị trí chữ chú thích (`TOP / MID / BOT / STA-LFT / END-RGT`) |
| `V` | `key_tool_select` | Công cụ: Con trỏ Chọn / Di chuyển (`Select`) |

### Thao tác chuột & phím bổ trợ khi đang nhập chữ / chỉnh sửa

| Thao tác | Chức năng |
| :--- | :--- |
| **Chuột phải lên biểu tượng công cụ** | Bật công cụ đó và mở ngay bảng màu/thuộc tính riêng của nó |
| **Chuột phải trên vùng vẽ** | Mở/đóng bảng màu của công cụ đang bật (không mở khi đang ở `Select` và không chọn hình) |
| **Cuộn con lăn chuột** | Tăng/giảm độ dày nét (`1–24 px`), cỡ chữ (`10–96 px`), hoặc bán kính cục tẩy (`4–48 px`) |
| **`Tab` / `Ctrl+B` / `Ctrl+I`** *(khi đang gõ chữ)* | Đổi font (`SANS / SERIF / MONO`), bật/tắt **In đậm**, **In nghiêng** |
| **Phím mũi tên / `Shift` + Mũi tên** *(khi đang gõ chữ)* | Dịch vị trí chữ chú thích `2 px` / `10 px` (hoặc kéo thả chuột trực tiếp trên ô chữ) |
| **`Esc`** | Thoát gõ chữ → đóng bảng màu → bỏ chọn hình → quay về `Select` → thoát ứng dụng |

---

## 7. Lệnh biên dịch & kiểm thử (Dành cho nhà phát triển)

```powershell
# Windows: kiểm tra Zero-Bloat, chạy test và build tối ưu dung lượng (KPI <= 1024 KB)
.\scripts\build.ps1
.\scripts\build.ps1 -Profile release
.\scripts\build.ps1 -SkipTests -MaxSizeKB 1024

# Linux: kiểm tra Zero-Bloat, chạy test và build tối ưu dung lượng
./scripts/build.sh
./scripts/build.sh --profile release

# Cargo workspace checks
cargo test --workspace
cargo clippy --workspace --all-targets -- -W clippy::perf -D warnings
cargo check-linux
```
