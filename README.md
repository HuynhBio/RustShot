<div align="center">

<img src="assets/icons/128x128.png" alt="RustShot" width="128" />

# RustShot

Công cụ chụp màn hình, chú thích trực quan và quay màn hình (MP4 / GIF + Âm thanh) siêu nhẹ cho Windows và Linux.<br />
Không framework GUI nặng, không tiến trình nền (`0 MB` idle RAM, `0.0%` idle CPU), tối ưu tuyệt đối dung lượng với Rust.

<p>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20(Alpha)-0078D4?style=flat" alt="Platform: Windows | Linux (Alpha)" />
  <img src="https://img.shields.io/badge/release-v0.1.0-0EA5E9?style=flat" alt="Release: v0.1.0" />
  <img src="https://img.shields.io/badge/binary-434.5%20KB-EA580C?style=flat" alt="Binary size: 434.5 KB" />
  <img src="https://img.shields.io/badge/built%20with-Rust-CE422B?style=flat" alt="Built with Rust" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-22C55E?style=flat" alt="License: GPL-3.0" /></a>
</p>

<p>
  <strong>Tiếng Việt</strong> ·
  <a href="README.en.md">English</a> ·
  <a href="command.md">Lệnh CLI &amp; 37 Phím tắt</a> ·
  <a href="CHANGELOG.md">Nhật ký thay đổi</a> ·
  <a href="EDIT.MD">Kế hoạch Editor</a>
</p>

</div>

> [!NOTE]
> **Lưu ý về bản Linux (Alpha):** Phiên bản **Linux** (Wayland & X11) hiện đang ở giai đoạn **Alpha**. Các tính năng cốt lõi (chụp màn hình, chú thích, quay màn hình PipeWire/X11, ghim ảnh, phím tắt) đã hoạt động nhưng một số hành vi có thể khác nhau tùy môi trường desktop/compositor (GNOME, KDE Plasma, Hyprland, Sway, Cinnamon...) và đang tiếp tục được hoàn thiện. Phiên bản **Windows** là bản hỗ trợ đầy đủ nhất hiện tại.

### Ảnh chụp màn hình (Screenshots)

| Chụp vùng & Thanh công cụ chú thích SDF | Quay màn hình Click-Through (MP4 / GIF + Âm thanh) |
| :---: | :---: |
| ![Giao diện chụp vùng và thanh công cụ chú thích RustShot](Screenshots/2.png) | ![Giao diện quay màn hình click-through và thanh điều khiển nổi RustShot](Screenshots/1.png) |

---

## 1. Thông tin chi tiết & Chỉ số hiệu năng (KPI)

RustShot được thiết kế để thay thế các công cụ chụp màn hình truyền thống (như Flameshot) nhưng nhẹ hơn hàng chục lần nhờ loại bỏ hoàn toàn các thư viện GUI/codec/runtime cồng kềnh và làm việc trực tiếp với API hệ điều hành.

| Tiêu chí | Mục tiêu thiết kế | Thực đo hiện tại |
| :--- | :--- | :--- |
| **Kích thước file thực thi (`release-min`)** | `< 1 MB` (`1024 KB`) | **`394.5 KB`** (`403,968 bytes`) |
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
- **Chụp 1 cửa sổ (Window):** Tự động nhận diện và bám khung cửa sổ khi rê chuột trong giao diện chụp, hoặc chụp tức thì cửa sổ đang focus bằng lệnh `RustShot --screenshot window`.
- **Toàn màn hình & Đa màn hình:** Hỗ trợ chụp toàn bộ màn hình ảo (`full` hoặc `Ctrl+A`), chụp riêng từng màn hình (`screen [số]`), xử lý chuẩn tọa độ âm (màn hình đặt bên trái/trên màn hình chính) và tỷ lệ **HiDPI**.
- **Chụp cuộn trang dài (Scrolling Capture — Thủ công & Tự động):** Nút **Chụp cuộn** ngay trên thanh công cụ với 2 chế độ tách biệt **`MANUAL`** (mặc định: bạn tự cuộn tay bằng chuột/phím, tự bỏ qua nếu lỡ cuộn ngược lên) và **`AUTO`** (tự cuộn và tự dừng khi chạm đáy trang); tự động loại trùng thanh Header/Footer cố định.
- **Tách nền thông minh (AI CPU + Thuật toán Multi-Cue V3 — Nền trong suốt & Nền trắng):**
  - Bấm nút **Tách nền** (`Ctrl+B`) để xoay vòng **Nền trong suốt (PNG 32-bit RGBA)** → **Nền trắng tinh (`#FFFFFF`)** → **Tắt**.
  - Tự ưu tiên chạy **AI CPU (`RMBG-1.4` / `U2-Netp` qua ONNX Runtime nạp động, kèm tinh chỉnh cạnh độ phân giải cao `refine_ai_matte_edges`)** khi đã bật AI trong Cài đặt (`AI: BẬT`) và có model trong thư mục `models/` cạnh file thực thi; giữ **`Shift` + bấm** để ép chạy tức thì **Thuật toán V3 thuần `#![no_std]`** (phân cụm màu 32³ + nội suy trường nền 2D Harmonic 16×16, tự nhận diện & xóa nền caro giả trong suốt, chặn loang tại cạnh tương phản thấp / bóng đổ mềm / chủ thể pastel, đục lỗ chữ `O`/`A`/`8` bảo toàn ánh mắt, khôi phục alpha chống răng cưa 3 vòng & khử viền ClearType), cuộn chuột chỉnh độ nhạy `8–120`, và tự fallback mượt sang V3 khi chưa bật/cài AI.
- **Quét chữ OCR đa ngôn ngữ (`Ctrl+E`):**
  - Bấm nút **OCR** (`Ctrl+E`) để quét chữ trên vùng chọn và **copy thẳng UTF-8 vào Clipboard rồi thoát ngay (`0 MB` RAM)**; giữ **`Shift` + bấm** (hoặc `Ctrl+Shift+E`) để mở cửa sổ **Xem & Chỉnh sửa văn bản (`Copy` / `Lưu .txt`)**.
  - Hỗ trợ 3 gói model CPU tùy chỉnh trong `RustShot --setting` / `[AI]` (`lite`, `standard`, `multilingual` Việt/Anh/CJK), kèm dự phòng **Windows Native OCR (`Windows.Media.Ocr`, 0 MB model)** ngay trên Windows 10/11.
- **Lưu nhanh, Lưu thành & Ghim đối chiếu (Pin):** Hỗ trợ xuất PNG chuẩn xác qua WIC (Windows) và `libpng` (Linux), sao chép thẳng vào Clipboard (`Ctrl+C`), xuất luồng PNG thô ra `stdout` (`-r`), hoặc **Ghim ảnh nổi (Pin / `Ctrl+P`)** luôn nổi trên mọi ứng dụng kèm viền cam `1px`, phóng to/thu nhỏ (`25%–400%`), chỉnh **độ trong suốt (`Ctrl + Cuộn chuột`, `25%–100%`)** để đặt đè đối chiếu thông tin, và đặt lại nhanh `100%` (bấm đúp / `0` / `R`).

### Bộ công cụ chú thích sắc nét (SDF Anti-Aliased — Lõi `DrawCanvas` dùng chung)
- **Đầy đủ 15 công cụ vẽ:** Con trỏ chọn (`Select`), Bút chì (`Pencil`), Đường thẳng (`Line`), Mũi tên (`Arrow` — hỗ trợ cả **1 đầu `--->`** và **2 đầu `<--->`**), **Mũi tên đo kích thước `|<-- 1200 mm -->|`** (`Dimension`, giữ `Shift` khóa góc 45°/90°), Bút dạ quang trong suốt (`Marker` — nhìn rõ chữ bên dưới), **Hình chữ nhật rỗng & đặc**, **Hình tròn/Elip rỗng & đặc**, Đánh số thứ tự tự động (**Counter**), **Che mờ Khối (`Pixelate`) & Bút làm mờ tự do (`Blur Brush`, `Shift+B`)**, **Văn bản (`Text`)**, và **Cục tẩy (`Eraser` — xóa từng phần nét vẽ hoặc xóa hình)**.
- **Gõ ghi chú liền tay, tự tách khoảng trống `<--- text --->` & xoay liên tục 360°:** Vẽ xong **Mũi tên**, **Đường đo**, **Đường thẳng**, **Hình chữ nhật** hoặc **Hình tròn** là gõ ngay lời ghi chú tiếng Việt UTF-8 không cần đổi công cụ; hỗ trợ 5 vị trí đặt chữ (`TOP / MID / BOT / STA-LFT / END-RGT`), khi đặt ở **`MID`** trên đường thẳng/mũi tên/đường đo thì **thân đường tự động tách khoảng trống quanh chữ (`--- text ---`, `<--- text --->`)**; kéo dời, đổi kích thước hay xoay hình liên tục `360°` đều kéo ghi chú đi theo mượt mà không nhảy vị trí.
- **Dời, Thay đổi kích thước 8 điểm, Xoay không biến dạng, Đổi độ dày nét & Hoàn tác:**
  - Ở chế độ Chọn (`Select`), bấm chọn bất kỳ hình đã vẽ nào để **kéo dời**, kéo **8 điểm điều khiển (4 góc + 4 cạnh)** cho cả nét Bút chì (Pencil) lẫn các hình khối, hoặc kéo **2 điểm đầu/cuối** cho Đường thẳng / Mũi tên / Thanh đo.
  - **Xoay `±15°`** (`R` / `Shift+R`) lưu gốc hình bất biến nên xoay liên tục nhiều lần không bao giờ bị biến dạng.
  - **Cuộn con lăn chuột** khi đang chọn hình để **tăng/giảm trực tiếp độ dày nét (`1–24 px`)** hoặc **cỡ chữ (`12–96 px`)** của chính hình đó.
  - Đổi màu trực tiếp từ bảng màu HSV, sửa lại chữ (bấm lần 2 / `Enter`), xóa (`Delete` / `Backspace`), và **Undo/Redo** (`Ctrl+Z` / `Ctrl+Shift+Z`).
  - Bấm **`Esc`** khi đang bật công cụ vẽ sẽ trả về **con trỏ mặc định (`Select`)** trước; bấm `Esc` lần nữa mới thoát.
- **Công cụ Văn bản (Text) đầy đủ:** Hỗ trợ gõ tiếng Việt (UTF-8), con trỏ nhập liệu rõ ràng, tùy chọn họ font (**Sans / Serif / Mono**), cỡ chữ, **Chữ đậm (Bold)** và *Chữ nghiêng (Italic)*.
- **Bảng chọn màu HSV 16.7 triệu màu & Hút màu (Eyedropper):** Chọn màu trực quan với ô SV, thanh Hue, 8 màu mẫu nhanh và công cụ hút màu (`G`) trực tiếp từ màn hình.
- **Con trỏ thông minh:** Tự đổi biểu tượng con trỏ theo công cụ (bút vẽ, bút dạ quang, chữ thập...), hiển thị vòng tròn vùng cọ và nhãn kích thước nét vẽ (`px`) trực tiếp bên con trỏ.
- **Tải nhanh lên Imgur:** Tích hợp tải ảnh lên Imgur và tự copy liên kết vào Clipboard.

### Quay màn hình (MP4 phần cứng & GIF tích hợp + Âm thanh + Hiệu ứng chuột + Vẽ trực tiếp)
- **Khung viền Click-Through:** Sau khi chọn vùng và bấm nút **Quay (Record)**, lớp phủ đóng băng biến mất và chuyển thành khung viền cam `#EA580C` vẽ **bên ngoài** vùng quay — mọi thao tác chuột bên trong đi xuyên qua bình thường và khung viền không bao giờ dính vào video.
- **Thanh điều khiển nổi (Mini Control Bar):**
  - Chọn định dạng **`MP4`** hoặc **`GIF`**, bật/tắt **Âm thanh máy tính (Loa)** và **Micro** **bất cứ lúc nào** (trước khi quay, giữa lúc đang quay, hoặc lúc tạm dừng — không cần khởi động lại phiên quay).
  - **6 Hiệu ứng chuột** mở sẵn dưới nút Con trỏ khi bắt đầu quay (bấm nút Con trỏ để cất/mở lại, tất cả mặc định tắt): **Làm nổi con trỏ** (vòng sáng), **Con trỏ to dễ thấy** (Mũi tên / Bàn tay chỉ, 6 màu — Windows thay trực tiếp con trỏ máy tới khi quay xong; Linux hiện trong video), **Làm nổi cú nhấp** (vòng sóng lan tỏa), **Hình con chuột HUD** (sáng nút đang nhấp), **Tiếng nhấp chuột** (tổng hợp PCM 48 kHz), và **Kính lúp** (giữ `Ctrl` phóng to `2×` quanh con trỏ, ngắm xong nhả `Ctrl` rồi nhấp). Trên Windows, tất cả hiệu ứng chuột hiển thị trực tiếp ngay trên màn hình khi đang quay đồng thời ghi đầy đủ con trỏ hệ thống vào video thành phẩm.
  - **Vẽ, Chỉnh sửa & Làm mờ trực tiếp ngay khi đang quay (dùng chung 100% lõi `DrawCanvas` với chế độ Chụp ảnh):**
    - Bấm nút **Bút vẽ** để mở khay **15 công cụ** (nút **`SELECT`** tường minh với mức ưu tiên dưới hiệu ứng con trỏ lớn, Bút chì, Đường thẳng, Mũi tên 1/2 đầu, Thanh đo, Dạ quang, Khung rỗng/đặc, Tròn rỗng/đặc, Đếm số, Che mờ khối `Pixelate`, Bút làm mờ tự do `Blur Brush`, Nhập văn bản UTF-8 và Cục tẩy từng phần).
    - Hỗ trợ đầy đủ **giữ `Shift` khóa góc `45°` / bước xoay `15°`, con trỏ động theo ngữ cảnh (resize/xoay/di chuyển), thanh nổi mini khi nhập Text (`Font | POS | B | I | Màu`), phím mũi tên dịch chữ, phím tắt chọn nhanh 15 công cụ, làm mờ thật trực tiếp ngay trên màn hình (Windows & Linux X11), `UNDO`/`REDO`, `CLR`**, và **bảng màu HSV theo từng công cụ** (gắn sẵn trên thanh quay + **nhấp chuột phải** trên vùng vẽ).
  - Khi đang quay: hiển thị bộ đếm `MM:SS`, nút **Tạm dừng / Tiếp tục (Pause/Resume)** và **Dừng & Lưu (Stop / Esc)**.
- **Mã hóa tối ưu theo nền tảng:**
  - **Windows:** Quay **MP4 (H.264)** tăng tốc phần cứng qua **Windows Media Foundation** (`IMFSinkWriter` + NV12), ghi kèm con trỏ chuột hệ thống thực; thu âm **WASAPI Loopback** (âm thanh hệ thống) + **WASAPI Capture** (Micro), trộn PCM stereo 48 kHz và mã hóa **AAC 128 kbps** với bộ đồng bộ PTS chống lệch tiếng khi Pause/Resume.
  - **Linux (Alpha):**
    - **Wayland:** Quay 30 FPS qua **PipeWire** (`org.cinnamon.Muffin.ScreenCast` / `org.gnome.Mutter.ScreenCast` / `org.freedesktop.portal.ScreenCast` + `gst-launch-1.0 pipewiresrc`, tự chuẩn hóa HiDPI và tự lưu `restore_token` tại `~/.cache/rustshot_pw_token` để bỏ qua hộp thoại chọn màn hình từ lần quay thứ 2) hoặc `zwlr_screencopy` (Sway/Hyprland).
    - **X11:** Chụp trực tiếp qua `XShmGetImage` / `XGetImage`.
    - Truyền luồng sang `ffmpeg` (H.264 + âm thanh **PipeWire / PulseAudio** AAC); nếu thiếu `ffmpeg` sẽ tự động fallback mượt sang bộ mã hóa **GIF89a + LZW** tích hợp sẵn trong `shot-core`.

### Tương thích Linux DE / WM *(Alpha — Native Wayland + Dự phòng XWayland/X11)*
- **Hỗ trợ Wayland thuần toàn diện (không cần XWayland) + tự động dự phòng XWayland/X11:**
  - **Lớp phủ chụp ảnh (Overlay):** Thuần Wayland qua `zwlr_layer_shell_v1` (Hyprland, Sway, KDE Plasma 6, COSMIC, River, LabWC, Niri) và `xdg_shell` fullscreen (GNOME, Cinnamon), kèm `wp_viewporter` (HiDPI sắc nét) và nhập tiếng Việt UTF-8 qua `libxkbcommon.so.0`.
  - **Clipboard thuần Wayland:** Hỗ trợ `ext_data_control_manager_v1` và `zwlr_data_control_manager_v1` (kèm tự động dự phòng XWayland/X11).
  - **Chụp đa màn hình Wayland:** Tự động ghép tọa độ nhiều màn hình qua `zwlr_screencopy_manager_v1` + `zxdg_output_manager_v1`.
  - **Giao diện nổi & Quay màn hình thuần Wayland:** Cửa sổ **Settings Bar**, **Mode Picker Bar**, **Pin Window** (hỗ trợ kéo thả + cuộn chuột phóng to/thu nhỏ qua `wp_viewporter`) và **Khung quay Click-Through** (`zwlr_layer_shell_v1` + `wl_surface::set_input_region` rỗng) đều chạy thuần Wayland với góc bo tròn trong suốt SDF premultiplied alpha (`WL_SHM_FORMAT_ARGB8888`), và tự động cắt góc bo tròn bằng X11 SHAPE (`XShapeCombineRectangles`) khi chạy trên X11/XWayland.
- **Chụp cửa sổ bấm 1 chạm (`RustShot --screenshot window`):** Hỗ trợ đầy đủ không bật hộp thoại chụp ảnh hệ điều hành trên **Cinnamon** (`SelectWindow`), **KDE Plasma Wayland** (`spectacle -u -w -b -n`), **Hyprland / Sway** (`hyprctl` / `swaymsg`), **mọi DE/WM X11** (`XGrabPointer`), và thuật toán nhận diện cửa sổ thuần `#![no_std]` (`detect_window_rects`) loại bỏ bóng đổ mềm & bám khít góc bo tròn trên **GNOME Wayland**.
- **Thư mục lưu mặc định:** Khi `save_dir` trong `rustshot.ini` để trống, ảnh/video mặc định lưu vào thư mục **`output/`** nằm cạnh file thực thi `RustShot` (tự tạo nếu chưa có; dự phòng `~/Pictures` / `%USERPROFILE%\Pictures` nếu thư mục cài đặt chỉ đọc) và in rõ đường dẫn file ra `stdout`.

### Cài đặt gọn nhẹ, Tùy chỉnh 36 phím tắt & Đa ngôn ngữ
- **Cửa sổ Cài đặt phím tắt (`RustShot --settings shortcut`):** Mở giao diện riêng cho phép gán phím tắt tùy ý cho **toàn bộ 36 chức năng** của ứng dụng (chụp màn hình, lưu/copy/ghim/tải lên, tách nền, quét OCR, quay video, chụp cuộn, toàn bộ 13 công cụ vẽ + Cục tẩy + Con trỏ chọn, đổi kiểu nét vẽ, đổi vị trí chữ chú thích, xoay/xóa hình, bảng màu, hút màu...), hỗ trợ **Khôi phục mặc định (Reset)** và tự đồng bộ vào `rustshot.ini`.
- Cửa sổ cài đặt nổi (`RustShot --settings`) gồm 2 hàng gọn nhẹ: **Chế độ chụp mặc định**, **Ngôn ngữ (`EN`/`VI`)**, **Phím tắt**, **Thư mục lưu mặc định**, và hàng cấu hình **AI CPU** (**`AI: BẬT/TẮT`** — tự động tải `onnxruntime` + bộ model vào thư mục `models/` cạnh file thực thi khi bật & lưu, `BG Engine`, `OCR Engine`).
- Thanh chọn chế độ nhanh (`RustShot -g` / `RustShot --gui`).

---

## 3. Hướng dẫn sử dụng chi tiết

### 3.1. Sử dụng qua dòng lệnh (CLI)

```text
RustShot [HÀNH_ĐỘNG] [TÙY_CHỌN]
```

| Lệnh / Cờ | Ý nghĩa |
| :--- | :--- |
| *(không tham số)* | Chạy theo chế độ mặc định cấu hình trong `rustshot.ini` (mặc định là `-s region`) |
| `-s, --screenshot <region\|full\|window\|screen>` | Chụp vùng chọn (`region`), toàn màn hình (`full`), cửa sổ đang mở (`window`), hoặc 1 màn hình (`screen`) |
| `-g, --gui` | Mở thanh chọn chế độ chụp nhanh (Chọn vùng / Cửa sổ / Toàn màn hình) |
| `--record [mp4\|gif]` | Chọn vùng và vào thẳng chế độ **Quay màn hình** (`--fps`, `--audio`/`--no-audio`, `--mic`/`--no-mic`, `--fx`, `--cursor-shape`, `--cursor-color`, `--draw`) |
| `--scroll` | Chọn vùng và vào thẳng chế độ **Chụp cuộn trang dài** |
| `--ocr [copy\|preview\|stdout]` | Chọn vùng và chạy ngay **Quét chữ OCR** (`copy`, cửa sổ `preview`, hoặc xuất `stdout` / `-o`) |
| `--pin [file.png]` | Ghim 1 ảnh PNG có sẵn lên màn hình, hoặc ghim ngay ảnh vừa chụp khi đi kèm `-s` / `--scroll` |
| `--settings [general\|shortcut]` | Mở cửa sổ Cài đặt chung (`--settings`) hoặc Cài đặt 36 phím tắt (`--settings shortcut`) |
| `--config <list\|get <k>\|set <k=v>\|reset>` | Đọc/ghi trực tiếp mọi cấu hình & 36 phím tắt trong `rustshot.ini` qua CLI |
| `--ai <status\|install\|remove>` | Quản lý mô hình AI OCR (dùng kèm `--profile <lite\|standard\|multilingual>` khi cài) |
| `-o, --output <file>` | Lưu tệp đầu ra vào đường dẫn chỉ định |
| `-m, --monitor <số>` | Chọn chỉ số màn hình từ `0` cho `-s screen` |
| `-d, --delay <ms>` | Trễ trước khi chụp tính bằng mili-giây (vd: `-d 2000` là chờ 2 giây) |
| `-c, --clipboard` / `-r, --raw` | Sao chép ảnh PNG thẳng vào Clipboard (`-c`) hoặc xuất PNG thô ra `stdout` (`-r`) |
| `--upload` / `--open` | Tải ảnh chụp lên Imgur (`--upload`) hoặc mở ngay bằng ứng dụng mặc định (`--open`) |
| `--auto` / `--last` | Tự chấp nhận ngay khi thả chuột (`--auto`) / Khôi phục vùng chọn gần nhất (`--last`) |
| `--bg-remove` / `--bg-algo` / `--bg-tol` | Tách nền (`off\|transparent\|white`), thuật toán (`rgb\|cbcr\|v3`), độ nhạy (`8..120`) |
| `--tool` / `--color` / `--size` / `--stroke` / `--caption-pos` | Chọn sẵn công cụ vẽ, màu `#RRGGBB`, cỡ nét/chữ, kiểu nét và vị trí chú thích |
| `-l, --lang <en\|vi>` | Đặt ngôn ngữ giao diện (`en`: Tiếng Anh, `vi`: Tiếng Việt) |
| `-v, --version` / `-h, --help` | Hiển thị phiên bản / hướng dẫn sử dụng (xem chi tiết đầy đủ tại [command.md](command.md)) |

#### Một số ví dụ thực tế

```powershell
# Mở cửa sổ cài đặt với giao diện tiếng Việt
RustShot --settings -l vi

# Mở cửa sổ tùy chỉnh 36 phím tắt
RustShot --settings shortcut

# Kiểm tra & tải gói mô hình AI OCR (lite / standard / multilingual)
RustShot --ai status
RustShot --ai install --profile standard

# Chụp vùng chọn tương tác / Mở thanh chọn chế độ nhanh
RustShot -s region
RustShot -g

# Chụp toàn màn hình sau 3 giây và lưu vào Desktop
RustShot -s full -d 3000 -o C:\Users\Public\screenshot.png

# Chụp cửa sổ đang mở và copy thẳng vào Clipboard
RustShot -s window -c

# Chụp màn hình thứ 2 (chỉ số 1) và đẩy dữ liệu PNG ra stdout
RustShot -s screen -m 1 -r > monitor2.png

# Vào thẳng Quay màn hình (MP4/GIF + âm thanh/mic) / Chụp cuộn / Quét OCR
RustShot --record mp4 --audio --mic -o demo.mp4
RustShot --record gif -o clip.gif
RustShot --scroll -o page.png
RustShot --ocr
```

### 3.2. Phím tắt & Thao tác trong giao diện chụp

> Tất cả **36 phím tắt** bên dưới đều có thể đổi theo ý muốn bằng lệnh **`RustShot --settings shortcut`** (lưu trong mục `[Shortcuts]` của `rustshot.ini`).

| Thao tác / Phím tắt mặc định | Chức năng |
| :--- | :--- |
| **Kéo chuột trái** | Vẽ vùng chọn mới hoặc vẽ chú thích theo công cụ đang chọn |
| **Rê chuột + Nhấp chuột trái** *(khi chưa chọn vùng)* | Tự động bắt khung và chọn nhanh 1 cửa sổ |
| **Phím mũi tên (`↑ ↓ ← →`)** / **`Shift` + Mũi tên** | Dịch vùng chọn `1 px` — hoặc dịch vị trí chữ chú thích `2 px` / `10 px` khi đang nhập chữ |
| **Cuộn con lăn chuột (Scroll)** | Tăng/giảm độ dày nét vẽ (`1–24 px`), cỡ chữ (`10–96 px`), hoặc bán kính cục tẩy |
| **`1` – `9`, `0`, `B`, `T`, `E`, `V`** | Chọn nhanh công cụ: `1` Bút chì, `2` Đường thẳng, `3` Mũi tên, `4` Đo kích thước, `5` Dạ quang, `6` Chữ nhật rỗng, `7` Chữ nhật đặc, `8` Tròn rỗng, `9` Tròn đặc, `0` Đánh số, `B` Che mờ, `T` Văn bản, `E` Cục tẩy, `V` Chọn/Di chuyển |
| **`K`** / **`G`** | Mở **Bảng chọn màu & thuộc tính** của công cụ đang dùng (`K`) / **Hút màu Eyedropper** (`G`) |
| **`D`** / **`P`** | Đổi nhanh **kiểu nét vẽ** (`Liền → Đứt → Chấm → Gạch-chấm`, `D`) / Đổi **vị trí chữ chú thích** (`TOP / MID / BOT / STA-LFT / END-RGT`, `P`) |
| **`R`** / **`Shift + R`** | Xoay hình đang chọn `+15°` / `-15°` (không biến dạng, chữ chú thích xoay theo) |
| **`Delete` / `Backspace`** | Xóa hình chú thích đang chọn |
| **`Ctrl + Z`** / **`Ctrl + Shift + Z`** *(hoặc `Ctrl + Y`)* | Hoàn tác (Undo) / Làm lại (Redo) nét vẽ |
| **`Ctrl + A`** | Chọn nhanh toàn bộ màn hình |
| **`Ctrl + C`** | Sao chép ảnh vùng chọn (kèm chú thích) vào Clipboard và thoát |
| **`Ctrl + S`** / **`Ctrl + Shift + S`** | Lưu nhanh PNG (`Ctrl+S`) / Mở hộp thoại **Save As** (`Ctrl+Shift+S`) |
| **`Ctrl + P`** | Ghim ảnh nổi lên màn hình (**Pin**) để đối chiếu |
| **`Ctrl + U`** / **`Ctrl + O`** | Tải lên **Imgur** (`Ctrl+U`) / Mở bằng ứng dụng ngoài (`Ctrl+O`) |
| **`Ctrl + Shift + R`** / **`Ctrl + L`** | Bắt đầu **Quay màn hình** vùng chọn (`Ctrl+Shift+R`) / **Chụp cuộn** (`Ctrl+L`) |
| **`Ctrl + B`** / **`Ctrl + E`** | **Tách nền** trong suốt/trắng (`Ctrl+B`) / **Quét chữ OCR** (`Ctrl+E`, `Ctrl+Shift+E` xem & sửa) |
| **`Enter`** | Xác nhận lưu nhanh (hoặc sửa chữ của hình đang chọn) |
| **`Esc`** | Nếu đang bật công cụ vẽ → quay về con trỏ mặc định (`Select`); bấm lần nữa → hủy và thoát (`0 MB` RAM) |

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

[Shortcuts]
hotkey_region=PrintScreen
hotkey_fullscreen=Ctrl+PrintScreen
hotkey_window=Alt+PrintScreen
key_save=Ctrl+S
key_save_as=Ctrl+Shift+S
key_copy=Ctrl+C
key_pin=Ctrl+P
key_record=Ctrl+Shift+R
key_scroll=Ctrl+L
key_color_picker=K
key_eyedropper=G
key_tool_pencil=1
key_tool_text=T
key_rotate=R
key_delete=Delete

[AI]
ai_enabled = false
ai_profile = standard
bg_engine = auto
ocr_engine = auto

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
# Build bản tối ưu dung lượng siêu nhẹ (~255 KB, mặc định profile release-min)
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

