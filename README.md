# RustShot

**RustShot** là công cụ chụp màn hình, chú thích trực quan và quay màn hình (MP4 / GIF kèm âm thanh) siêu nhẹ, đa nền tảng (**Windows & Linux**), được viết hoàn toàn bằng **Rust** theo triết lý **Zero-Bloat** (không dùng framework GUI nặng, không chạy tiến trình nền, tối ưu tuyệt đối dung lượng và tài nguyên hệ thống).

- **Phiên bản:** `0.1.0`
- **Giấy phép:** `GPL-3.0-only` ([LICENSE](LICENSE))
- **Ngôn ngữ giao diện:** Tiếng Việt (`vi`) & Tiếng Anh (`en`)

### Ảnh chụp màn hình (Screenshots)

| Chụp vùng & Thanh công cụ chú thích SDF | Quay màn hình Click-Through (MP4 / GIF + Âm thanh) |
| :---: | :---: |
| ![Giao diện chụp vùng và thanh công cụ chú thích RustShot](Screenshots/2.png) | ![Giao diện quay màn hình click-through và thanh điều khiển nổi RustShot](Screenshots/1.png) |

---

## 1. Thông tin chi tiết & Chỉ số hiệu năng (KPI)

RustShot được thiết kế để thay thế các công cụ chụp màn hình truyền thống (như Flameshot) nhưng nhẹ hơn hàng chục lần nhờ loại bỏ hoàn toàn các thư viện GUI/codec/runtime cồng kềnh và làm việc trực tiếp với API hệ điều hành.

| Tiêu chí | Mục tiêu thiết kế | Thực đo hiện tại |
| :--- | :--- | :--- |
| **Kích thước file thực thi (`release-min`)** | `< 450 KB` (mục tiêu sâu `150–250 KB`) | **`213.5 KB`** (`218,624 bytes`) |
| **RAM khi không hoạt động (Idle)** | `0 MB` (chạy theo yêu cầu, thoát ngay sau khi xong) | **`0 MB`** |
| **CPU khi chờ thao tác (Idle)** | `0.0%` (100% Event-Driven, không vòng lặp 60/144Hz) | **`0.0%`** |
| **RAM khi chụp/chỉnh sửa 1080p** | `< 14 MB` (Single-Buffer + Dirty-Rect) | **`< 14 MB`** |
| **Thời gian khởi chạy lạnh (Cold Start)** | `< 15 ms` | **`< 15 ms`** |
| **Phụ thuộc ngoài (Zero-Bloat)** | Windows: chỉ `windows-sys` tối giản; Linux: `0` crate binding (`dlopen`) | **Đạt 100%** |

### Kiến trúc Workspace

```text
RustShot/
├── .cargo/config.toml        # Cờ linker tối ưu dung lượng & alias `cargo check-linux`
├── rust-toolchain.toml       # Ghim Rust Nightly + component `rust-src` ổn định
├── Cargo.toml                # Workspace root & profile `release` / `release-min`
├── scripts/
│   ├── build.ps1              # Script kiểm tra phụ thuộc & build tự động cho Windows
│   ├── build.sh               # Script kiểm tra phụ thuộc & build tự động cho Linux
│   └── install-deps-linux.sh  # Script phát hiện distro & cài phụ thuộc Linux còn thiếu
└── crates/
    ├── shot-core/            # `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]`, 0 phụ thuộc OS
    │                         # (State, DirtyRect, SDF 2D rasterizer, Pixelate/Blur, Toolbar, GIF LZW, INI)
    ├── shot-platform/        # Giao tiếp OS & FFI tách biệt qua `#[cfg(windows)]` và `#[cfg(target_os = "linux")]`
    │                         # (Win32/DXGI/WIC/WASAPI/Media Foundation & Wayland/X11/libpng/FreeType/ffmpeg)
    └── shot-app/             # Điểm khởi chạy, bộ phân tích CLI thủ công, cửa sổ ghim ảnh (Pin)
```

---

## 2. Tính năng nổi bật

### Chụp màn hình đa chế độ
- **Chọn vùng (Region):** Kéo thả vùng tùy ý, hỗ trợ tinh chỉnh chính xác từng pixel bằng phím mũi tên.
- **Chụp 1 cửa sổ (Window):** Tự động nhận diện và bám khung cửa sổ khi rê chuột trong giao diện chụp, hoặc chụp tức thì cửa sổ đang focus bằng lệnh `RustShot window`.
- **Toàn màn hình & Đa màn hình:** Hỗ trợ chụp toàn bộ màn hình ảo (`full` hoặc `Ctrl+A`), chụp riêng từng màn hình (`screen [số]`), xử lý chuẩn tọa độ âm (màn hình đặt bên trái/trên màn hình chính) và tỷ lệ **HiDPI**.
- **Chụp cuộn trang dài (Scrolling Capture):** Nút **Chụp cuộn** ngay trên thanh công cụ — tự cuộn (Auto-Scroll) hoặc cuộn tay ghép trang web, tài liệu, đoạn chat dài thành 1 ảnh PNG duy nhất; tự động loại trùng thanh Header/Footer cố định và dừng khi chạm đáy trang.
- **Lưu nhanh, Lưu thành & Ghim đối chiếu (Pin):** Hỗ trợ xuất PNG chuẩn xác qua WIC (Windows) và `libpng` (Linux), sao chép thẳng vào Clipboard (`Ctrl+C`), xuất luồng PNG thô ra `stdout` (`-r`), hoặc **Ghim ảnh nổi (Pin / `Ctrl+P`)** luôn nổi trên mọi ứng dụng kèm viền cam `1px`, phóng to/thu nhỏ (`25%–400%`), chỉnh **độ trong suốt (`Ctrl + Cuộn chuột`, `25%–100%`)** để đặt đè đối chiếu thông tin, và đặt lại nhanh `100%` (bấm đúp / `0` / `R`).

### Bộ công cụ chú thích sắc nét (SDF Anti-Aliased)
- **Đầy đủ công cụ vẽ:** Bút chì (Pencil), Đường thẳng (Line), Mũi tên (Arrow), **Mũi tên đo kích thước `|<-- 1200 mm -->|`** (Dimension Arrow, giữ `Ctrl` khóa góc 45°/90°), Hình chữ nhật rỗng & đặc, Hình tròn/Elip, Bút dạ quang trong suốt (Highlight/Marker — nhìn rõ chữ bên dưới), **Che mờ / Redact** (Pixelate & Box Blur cho SĐT, email, địa chỉ), Đánh số thứ tự tự động (**Counter**).
- **Gõ ghi chú liền tay sau khi vẽ:** Vẽ xong **Mũi tên**, **Khung chữ nhật** hoặc **Mũi tên đo kích thước** là có thể gõ ngay lời ghi chú / số đo tiếng Việt UTF-8 mà không cần đổi sang công cụ Chữ.
- **Dời, Xoay, Sửa, Xoá & Hoàn tác hình đã vẽ:** Ở chế độ Chọn (`Select`), bấm chọn bất kỳ hình đã vẽ nào để **kéo dời**, **kéo 2 chấm đầu/cuối để chỉnh kích thước/hướng**, **xoay `±15°`** (`R` / `Shift+R`), **đổi màu trực tiếp**, **sửa lại chữ** (bấm lần 2 / `Enter`), **xóa** (`Delete` / `Backspace`), và **Undo/Redo** (`Ctrl+Z` / `Ctrl+Shift+Z`).
- **Công cụ Văn bản (Text) đầy đủ:** Hỗ trợ gõ tiếng Việt (UTF-8), con trỏ nhập liệu rõ ràng, tùy chọn họ font (**Sans / Serif / Mono**), cỡ chữ, **Chữ đậm (Bold)** và *Chữ nghiêng (Italic)*.
- **Bảng chọn màu HSV 16.7 triệu màu:** Chọn màu linh hoạt cho bút vẽ, dạ quang, hình khối và văn bản; có nút xác nhận thoát nhanh.
- **Con trỏ thông minh:** Tự đổi biểu tượng con trỏ theo công cụ (bút vẽ, bút dạ quang, chữ thập...), hiển thị vòng tròn vùng cọ và nhãn kích thước nét vẽ (`px`) trực tiếp bên con trỏ.
- **Tải nhanh lên Imgur:** Tích hợp tải ảnh lên Imgur và tự copy liên kết vào Clipboard.

### Quay màn hình (MP4 phần cứng & GIF tích hợp + Âm thanh + Hiệu ứng chuột + Vẽ trực tiếp)
- **Khung viền Click-Through:** Sau khi chọn vùng và bấm nút **Quay (Record)**, lớp phủ đóng băng biến mất và chuyển thành khung viền cam `#EA580C` vẽ **bên ngoài** vùng quay — mọi thao tác chuột bên trong đi xuyên qua bình thường và khung viền không bao giờ dính vào video.
- **Thanh điều khiển nổi (Mini Control Bar):**
  - Chọn định dạng **`MP4`** hoặc **`GIF`**, bật/tắt **Âm thanh máy tính (Loa)** và **Micro** **bất cứ lúc nào** (trước khi quay, giữa lúc đang quay, hoặc lúc tạm dừng — không cần khởi động lại phiên quay).
  - **6 Hiệu ứng chuột** mở sẵn dưới nút Con trỏ khi bắt đầu quay (bấm nút Con trỏ để cất/mở lại, tất cả mặc định tắt): **Làm nổi con trỏ** (vòng sáng), **Con trỏ to dễ thấy** (Mũi tên / Bàn tay chỉ, 6 màu — Windows thay trực tiếp con trỏ máy tới khi quay xong; Linux chỉ hiện trong video), **Làm nổi cú nhấp** (vòng sóng lan tỏa), **Hình con chuột HUD** (sáng nút đang nhấp), **Tiếng nhấp chuột** (tổng hợp PCM 48 kHz), và **Kính lúp** (giữ `Ctrl` phóng to `2×` quanh con trỏ, ngắm xong nhả `Ctrl` rồi nhấp).
  - **Vẽ & Làm mờ trực tiếp ngay khi đang quay:** Bấm nút **Bút vẽ** để vẽ tự do (`PEN`), mũi tên (`ARR`), khung (`BOX`) hoặc **làm mờ che SĐT/email/địa chỉ (`BLR`)** trực tiếp lên video đang quay (4 màu, `UNDO`, `CLR`).
  - Khi đang quay: hiển thị bộ đếm `MM:SS`, nút **Tạm dừng / Tiếp tục (Pause/Resume)** và **Dừng & Lưu (Stop / Esc)**.
- **Mã hóa tối ưu theo nền tảng:**
  - **Windows:** Quay **MP4 (H.264)** tăng tốc phần cứng qua **Windows Media Foundation** (`IMFSinkWriter` + NV12); thu âm **WASAPI Loopback** (âm thanh hệ thống) + **WASAPI Capture** (Micro), trộn PCM stereo 48 kHz và mã hóa **AAC 128 kbps** với bộ đồng bộ PTS chống lệch tiếng khi Pause/Resume.
  - **Linux:**
    - **Wayland:** Quay 30 FPS qua **PipeWire** (`org.cinnamon.Muffin.ScreenCast` / `org.gnome.Mutter.ScreenCast` / `org.freedesktop.portal.ScreenCast` + `gst-launch-1.0 pipewiresrc`, tự chuẩn hóa HiDPI và tự lưu `restore_token` tại `~/.cache/rustshot_pw_token` để bỏ qua hộp thoại chọn màn hình từ lần quay thứ 2) hoặc `zwlr_screencopy` (Sway/Hyprland).
    - **X11:** Chụp trực tiếp qua `XShmGetImage` / `XGetImage`.
    - Truyền luồng sang `ffmpeg` (H.264 + âm thanh **PipeWire / PulseAudio** AAC); nếu thiếu `ffmpeg` sẽ tự động fallback mượt sang bộ mã hóa **GIF89a + LZW** tích hợp sẵn trong `shot-core`.

### Tương thích Linux DE / WM (Native Wayland + Dự phòng XWayland/X11)
- **Hỗ trợ Wayland thuần toàn diện (không cần XWayland) + tự động dự phòng XWayland/X11:**
  - **Lớp phủ chụp ảnh (Overlay):** Thuần Wayland qua `zwlr_layer_shell_v1` (Hyprland, Sway, KDE Plasma 6, COSMIC, River, LabWC, Niri) và `xdg_shell` fullscreen (GNOME, Cinnamon), kèm `wp_viewporter` (HiDPI sắc nét) và nhập tiếng Việt UTF-8 qua `libxkbcommon.so.0`.
  - **Clipboard thuần Wayland:** Hỗ trợ `ext_data_control_manager_v1` và `zwlr_data_control_manager_v1` (kèm tự động dự phòng XWayland/X11).
  - **Chụp đa màn hình Wayland:** Tự động ghép tọa độ nhiều màn hình qua `zwlr_screencopy_manager_v1` + `zxdg_output_manager_v1`.
  - **Giao diện nổi & Quay màn hình thuần Wayland:** Cửa sổ **Settings Bar**, **Mode Picker Bar**, **Pin Window** (hỗ trợ kéo thả + cuộn chuột phóng to/thu nhỏ qua `wp_viewporter`) và **Khung quay Click-Through** (`zwlr_layer_shell_v1` + `wl_surface::set_input_region` rỗng) đều chạy thuần Wayland với góc bo tròn trong suốt SDF premultiplied alpha (`WL_SHM_FORMAT_ARGB8888`), và tự động cắt góc bo tròn bằng X11 SHAPE (`XShapeCombineRectangles`) khi chạy trên X11/XWayland.
- **Chụp cửa sổ bấm 1 chạm (`RustShot window`):** Hỗ trợ đầy đủ không bật hộp thoại chụp ảnh hệ điều hành trên **Cinnamon** (`SelectWindow`), **KDE Plasma Wayland** (`spectacle -u -w -b -n`), **Hyprland / Sway** (`hyprctl` / `swaymsg`), **mọi DE/WM X11** (`XGrabPointer`), và thuật toán nhận diện cửa sổ thuần `#![no_std]` (`detect_window_rects`) loại bỏ bóng đổ mềm & bám khít góc bo tròn trên **GNOME Wayland**.
- **Thư mục lưu mặc định:** Khi `save_dir` trong `rustshot.ini` để trống, ảnh/video mặc định lưu vào **`~/Pictures`** (Linux) hoặc **`%USERPROFILE%\Pictures`** (Windows) và in rõ đường dẫn file ra `stdout`.

### Cài đặt gọn nhẹ & Đa ngôn ngữ
- Cửa sổ cài đặt nổi (`RustShot --setting`) cho phép chọn: **Chế độ chụp mặc định**, **Ngôn ngữ (`EN`/`VI`)**, **Phím tắt** và **Thư mục lưu file mặc định**.
- Thanh chọn chế độ nhanh (`RustShot gui` / `RustShot --gui`).

---

## 3. Hướng dẫn sử dụng chi tiết

### 3.1. Sử dụng qua dòng lệnh (CLI)

```text
RustShot [gui | full | screen [số] | window | setting] [TÙY CHỌN]
```

| Lệnh / Cờ | Ý nghĩa |
| :--- | :--- |
| *(không tham số)* | Chạy theo chế độ mặc định cấu hình trong `rustshot.ini` (mặc định là chụp vùng tương tác) |
| `gui` hoặc `--gui` | Mở thanh chọn chế độ chụp nhanh (Chọn vùng / Cửa sổ / Toàn màn hình) |
| `full` | Chụp toàn bộ màn hình ảo (tất cả các màn hình) |
| `screen [số]` | Chụp riêng 1 màn hình theo chỉ số bắt đầu từ `0` (mặc định `0`) |
| `window` | Chụp ngay cửa sổ đang hoạt động (active window) |
| `setting` / `--setting` | Mở cửa sổ Cài đặt gọn nhẹ |
| `-p, --path <file>` | Lưu file ảnh PNG vào đường dẫn chỉ định |
| `-d, --delay <ms>` | Trễ trước khi chụp tính bằng mili-giây (vd: `-d 2000` là chờ 2 giây) |
| `-c, --clipboard` | Sao chép ảnh PNG thẳng vào Clipboard |
| `-r, --raw` | Xuất dữ liệu nhị phân PNG ra `stdout` |
| `--accept-on-select` | Tự động chấp nhận (lưu/copy) ngay khi thả chuột chọn vùng |
| `--last-region` | Tự động khôi phục khung vùng chọn của lần chụp trước |
| `--lang <en\|vi>` | Đặt ngôn ngữ giao diện (`en`: Tiếng Anh, `vi`: Tiếng Việt) |
| `-v, --version` | Hiển thị phiên bản ứng dụng |
| `-h, --help` | Hiển thị hướng dẫn sử dụng |

#### Một số ví dụ thực tế

```powershell
# Mở cửa sổ cài đặt với giao diện tiếng Việt
RustShot --setting --lang vi

# Mở thanh chọn chế độ chụp nhanh
RustShot gui

# Chụp toàn màn hình sau 3 giây và lưu vào Desktop
RustShot full -d 3000 -p C:\Users\Public\screenshot.png

# Chụp cửa sổ đang mở và copy thẳng vào Clipboard
RustShot window -c

# Chụp màn hình thứ 2 (chỉ số 1) và đẩy dữ liệu PNG ra stdout
RustShot screen 1 -r > monitor2.png
```

### 3.2. Phím tắt & Thao tác trong giao diện chụp

| Thao tác / Phím tắt | Chức năng |
| :--- | :--- |
| **Kéo chuột trái** | Vẽ vùng chọn mới hoặc vẽ chú thích theo công cụ đang chọn |
| **Rê chuột + Nhấp chuột trái** *(khi chưa chọn vùng)* | Tự động bắt khung và chọn nhanh 1 cửa sổ |
| **Phím mũi tên (`↑ ↓ ← →`)** | Dịch chuyển vùng chọn chính xác `1 px` |
| **`Shift` + Phím mũi tên** | Mở rộng / thu hẹp kích thước vùng chọn `1 px` |
| **Cuộn con lăn chuột (Scroll)** | Tăng / giảm độ dày nét vẽ hoặc cỡ chữ |
| **`Ctrl + A`** | Chọn nhanh toàn bộ màn hình |
| **`Ctrl + C`** | Sao chép ảnh vùng chọn (kèm chú thích) vào Clipboard và thoát |
| **`Ctrl + S`** | Lưu nhanh file PNG theo thư mục mặc định (`RustShot_YYYYMMDD_HHMMSS.png`) |
| **`Ctrl + Shift + S`** | Mở hộp thoại **Save As** để tự chọn nơi lưu và tên file |
| **`Ctrl + Z` / `Ctrl + Y`** | Hoàn tác (Undo) / Làm lại (Redo) nét vẽ |
| **`Enter`** | Xác nhận lưu nhanh (hoặc tải lên Imgur nếu bật `enter_uploads=true`) |
| **`Esc`** | Hủy bỏ và thoát ngay lập tức (`0 MB` RAM) |

### 3.3. Quy trình quay màn hình (MP4 / GIF + Âm thanh)

1. Mở RustShot và chọn vùng cần quay.
2. Nhấn nút **Quay màn hình (biểu tượng máy quay)** trên thanh công cụ.
3. Khung viền cam xuất hiện xung quanh vùng quay cùng **Thanh điều khiển nổi** đang ở trạng thái `READY`:
   - Nhấp nút **`MP4` / `GIF`** để chọn định dạng (MP4 mặc định 30 FPS; GIF mặc định 15 FPS).
   - *(Tùy chọn với MP4)* Nhấp biểu tượng **Loa** để thu âm thanh hệ thống và/hoặc biểu tượng **Micro** để thu giọng nói.
4. Nhấn nút **Bắt đầu (Play)** (hoặc phím `Space` / `Enter`) để bắt đầu quay.
5. Trong khi quay:
   - Nhấn nút **Pause / Resume** để tạm dừng hoặc tiếp tục (âm thanh và video tự đồng bộ, không bị lệch tiếng).
   - Nhấn nút **Stop** (hoặc `Esc`) để dừng và xuất file `.mp4` / `.gif` vào thư mục lưu mặc định.

### 3.4. File cấu hình `rustshot.ini` & Chế độ Portable

RustShot tự tìm `rustshot.ini` theo thứ tự:
1. Cùng thư mục chứa file thực thi `RustShot.exe` / `RustShot` (**Chế độ Portable** — chỉ cần đặt file `rustshot.ini` cạnh file chạy).
2. Thư mục cấu hình người dùng (`%APPDATA%\RustShot\rustshot.ini` trên Windows; `~/.config/rustshot/rustshot.ini` trên Linux).

Ví dụ nội dung `rustshot.ini`:

```ini
[General]
portable=false
language=vi
default_mode=region
save_dir=C:\Users\TenBan\Pictures\RustShot
accept_on_select=false
enter_uploads=false
dim_alpha=128

[Drawing]
default_color=0xFFEA580C
default_thickness=3
default_font=sans
default_font_size=24

[Hotkeys]
region=PrintScreen
full=Ctrl+PrintScreen
window=Alt+PrintScreen

[Imgur]
client_id=
```

---

## 4. Hướng dẫn Build chi tiết

### 4.1. Yêu cầu tiên quyết

#### Trên Windows
1. **Rustup** ([https://rustup.rs](https://rustup.rs)): Khi chạy lệnh trong thư mục dự án, `rustup` sẽ tự động đọc [rust-toolchain.toml](rust-toolchain.toml) để dùng đúng phiên bản `nightly-2026-12-29` và cài sẵn component `rust-src`.
2. **Visual Studio Build Tools (C++ / MSVC)** kèm **Windows 10/11 SDK** (chứa `link.exe` và `rc.exe` để nhúng biểu tượng ứng dụng).
3. *(Tùy chọn để kiểm tra chéo mã Linux ngay trên Windows)*:
   ```powershell
   rustup target add x86_64-unknown-linux-gnu
   ```

#### Trên Linux
1. **Rustup** ([https://rustup.rs](https://rustup.rs)) — tự động kích hoạt `rust-toolchain.toml`.
2. **Trình biên dịch C / Linker:** `gcc` hoặc `clang` (`build-essential` trên Ubuntu/Debian, `base-devel` trên Arch).
3. **Thư viện & công cụ hệ thống runtime (tải động qua `dlopen`, không cần gói `-dev` khi biên dịch):**
   - Bắt buộc cho ảnh/chữ: `libpng16`, `libfreetype6`.
   - Tùy phiên desktop: `libx11`, `libxext` (X11), `libwayland-client`, `libdbus-1` (Wayland portal / ScreenCast).
   - Quay màn hình MP4 & Wayland PipeWire: `ffmpeg` (có `libx264`), `gstreamer1.0-tools` + `gstreamer1.0-plugins-base` + `gstreamer1.0-plugins-good` + `gstreamer1.0-pipewire` (trên Arch/Manjaro: `ffmpeg gstreamer gst-plugins-base gst-plugins-good gst-plugin-pipewire`). Nếu thiếu `ffmpeg`, RustShot tự fallback sang GIF tích hợp.
   - Tùy chọn: `libcurl4` (tải lên Imgur).

```bash
# Cách nhanh nhất: tự động phát hiện distro (Debian/Ubuntu/Arch/Manjaro/Fedora/openSUSE/Alpine/Void/Solus/Gentoo)
# và cài chỉ các phụ thuộc còn thiếu:
./scripts/install-deps-linux.sh          # Kiểm tra & hỏi xác nhận trước khi cài
./scripts/install-deps-linux.sh -y       # Tự động cài không cần hỏi
./scripts/install-deps-linux.sh --check-only  # Chỉ kiểm tra, không cài
```

---

### 4.2. Cách 1: Build bằng Script tự động (Khuyên dùng)

Các script tự động thực hiện trọn gói 5 bước: kiểm tra Rust toolchain & `rust-src`, xác minh chính sách Zero-Bloat (cấm crate ngoài), chạy `cargo check` + `cargo test`, biên dịch binary và kiểm tra ngưỡng dung lượng KPI Gate.

#### Windows (PowerShell)

```powershell
# Build bản tối ưu dung lượng siêu nhẹ (~166 KB, mặc định profile release-min)
.\scripts\build.ps1

# Chỉ kiểm tra môi trường và chính sách phụ thuộc (không build)
.\scripts\build.ps1 -CheckOnly

# Build bản release thông thường (không cần build-std)
.\scripts\build.ps1 -Profile release

# Build bản debug để phát triển nhanh
.\scripts\build.ps1 -Profile dev

# Bỏ qua unit test và đặt ngưỡng kiểm tra kích thước 250 KB
.\scripts\build.ps1 -SkipTests -MaxSizeKB 250
```

File đầu ra (`release-min`): `target-min\x86_64-pc-windows-msvc\release-min\RustShot.exe`

#### Linux (Bash)

```bash
# Build bản tối ưu dung lượng siêu nhẹ (profile release-min)
# (scripts/build.sh đã được cấp sẵn quyền thực thi 755 trong Git)
./scripts/build.sh

# Chỉ kiểm tra môi trường, thư viện dlopen và chính sách Zero-Bloat
./scripts/build.sh --check-only

# Build bản release hoặc dev
./scripts/build.sh --profile release
./scripts/build.sh --profile dev

# Bỏ qua unit test và giới hạn kích thước tối đa 250 KB
./scripts/build.sh --skip-tests --max-size-kb 250
```

File đầu ra (`release-min`): `target-min/<target-triple>/release-min/RustShot`

---

### 4.3. Cách 2: Build thủ công từng bước

Nếu bạn muốn tự kiểm soát từng lệnh hoặc tích hợp vào hệ thống CI/CD riêng:

#### Bước 1: Chuẩn bị Toolchain (nếu `rustup` chưa tự tải)

```bash
rustup toolchain install nightly-2026-12-29 --profile minimal --component rust-src
```

#### Bước 2: Kiểm tra biên dịch & chạy toàn bộ Unit Test

```bash
# Kiểm tra toàn bộ 3 crate trong workspace
cargo check --workspace

# Chạy toàn bộ unit test (shot-core, shot-platform, shot-app)
cargo test --workspace

# (Tùy chọn trên Windows) Kiểm tra chéo đảm bảo mã Linux không lỗi biên dịch
cargo check-linux
```

#### Bước 3: Biên dịch các cấu hình

- **Bản phát triển (`dev`):**
  ```bash
  cargo build -p shot-app
  # Output: target/debug/RustShot(.exe)
  ```

- **Bản phát hành tiêu chuẩn (`release`):**
  ```bash
  cargo build -p shot-app --release
  # Output: target/release/RustShot(.exe)
  ```

- **Bản siêu nhẹ (`release-min` — biên dịch lại `std` với `panic=immediate-abort`):**

  *Trên Windows (PowerShell):*
  ```powershell
  $env:CARGO_PROFILE_RELEASE_MIN_PANIC = "immediate-abort"
  cargo build -p shot-app --profile release-min `
      --target x86_64-pc-windows-msvc --target-dir target-min `
      -Z build-std=std,panic_abort -Z panic-immediate-abort
  Remove-Item Env:CARGO_PROFILE_RELEASE_MIN_PANIC -ErrorAction SilentlyContinue
  ```
  *Output:* `target-min\x86_64-pc-windows-msvc\release-min\RustShot.exe`

  *Trên Linux (Bash):*
  ```bash
  TARGET_TRIPLE="$(rustc -vV | awk '/host:/ {print $2}')"
  CARGO_PROFILE_RELEASE_MIN_PANIC=immediate-abort \
  cargo build -p shot-app --profile release-min \
      --target "$TARGET_TRIPLE" --target-dir target-min \
      -Z build-std=std,panic_abort -Z panic-immediate-abort
  ```
  *Output:* `target-min/<target-triple>/release-min/RustShot`

> **Lưu ý về cờ Nightly:** Với các bản Rust Nightly cũ hơn 1.90 (chưa có `-Z panic-immediate-abort`), thay `-Z panic-immediate-abort` và biến môi trường bằng `-Z build-std-features=panic_immediate_abort`. Các script trong `scripts/` tự động nhận diện cờ phù hợp cho bạn.

---

## 5. Giấy phép

Dự án được phát hành theo giấy phép **GNU General Public License v3.0 (GPL-3.0-only)**. Xem chi tiết tại tệp [LICENSE](LICENSE).

