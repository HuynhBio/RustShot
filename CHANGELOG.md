# Nhật ký thay đổi (Changelog)

> **Ngôn ngữ / Language:** **Tiếng Việt** | [English](CHANGELOG.en.md)

Mọi thay đổi quan trọng của **RustShot** đều được ghi nhận tại tệp này theo chuẩn [Keep a Changelog](https://keepachangelog.com/vi/1.1.0/) và quy tắc đánh phiên bản [Semantic Versioning](https://semver.org/).

---

## [Unreleased]

### Tính năng mới (Added)
- **Bút làm mờ tự do (`Blur Brush`):** Công cụ vẽ nét làm mờ tự do dạng cọ (2-pass separable box blur + mặt nạ SDF, phím tắt `Shift+B`, `--tool blur-brush`), hoạt động đồng nhất trên cả Screenshot và Record.
- **Tự động tách đường kẻ cho chữ ở giữa (`<--- text --->`) & Mũi tên 2 đầu (`<--->`):** Khi đặt vị trí ghi chú ở **`MID`** (hoặc kéo chữ vào giữa thân) trên Đường thẳng (`Line`), Mũi tên (`Arrow`) hoặc Đường đo (`Dimension`), thân đường tự động tách khoảng trống gọn gàng quanh chữ theo mọi góc xoay và kiểu nét; bảng Style của Mũi tên bổ sung tùy chọn đầu mũi tên 1 đầu (`--->`) và 2 đầu (`<--->`).
- **Lớp phủ trực tiếp 32-bit ARGB trên Linux X11 Record (`X11LiveOverlay`) & Live Blur thật:** Hiển thị trực tiếp nét vẽ, hiệu ứng chuột và **Blur / Pixelate thật** ngay trên màn hình khi đang quay trên cả Windows (`UpdateLayeredWindow`) lẫn Linux X11 (từ ảnh nền sạch chụp giống Screenshot).
- **Nút `Select` tường minh & Thứ tự ưu tiên con trỏ trong Record:** Nút `Select` được tách riêng với màu nhấn xanh `#38BDF8` + nhãn **`SELECT`**, đặt mức ưu tiên con trỏ chuẩn: `Công cụ vẽ đang bật > Hiệu ứng con trỏ lớn (large_cursor) > Select`.
- **Thư mục lưu mặc định `output/` cạnh file thực thi:** Khi `save_dir` trong `rustshot.ini` để trống, ảnh và video tự động lưu vào `<thư_mục_chứa_RustShot>/output/`.
- **Tùy chọn `--fresh` / `-Fresh` cho script build:** `scripts/build.sh --fresh` và `scripts/build.ps1 -Fresh` tự động `git fetch` & `git pull --ff-only` trước khi biên dịch.
- **Kế hoạch công cụ chỉnh sửa ảnh tích hợp ([EDIT.MD](EDIT.MD)):** Tài liệu kiến trúc và lộ trình 5 giai đoạn cho RustShot Editor tái sử dụng `DrawCanvas`.

### Thay đổi & Cải tiến (Changed)
- **Hợp nhất lõi vẽ `DrawCanvas` (`crates/shot-core/src/canvas.rs`):** Gộp chung 1:1 toàn bộ 15 công cụ vẽ giữa Screenshot và Record (xóa hơn 1.100 dòng trùng lặp), mang đầy đủ **giữ `Shift` khóa góc `45°` / bước xoay `15°`**, **con trỏ động theo ngữ cảnh** (resize/xoay/di chuyển), **thanh nổi mini khi nhập Text (`Font | POS | B | I | Màu`)**, **phím mũi tên dịch chữ (`±2px` / `Shift ±10px`)**, và **phím tắt chọn nhanh 15 công cụ** sang chế độ Record trên cả Windows & Linux.
- **Thống nhất thuật toán Blur & Pixelate:** Cả Screenshot và Record gọi chung `apply_pixelate_band_from_slice` và `draw_blur_brush_from_bg_slice` (sửa lỗi premultiply 2 lần và viền tối trên overlay trong suốt).
- **Sắp xếp lại giao diện Cài đặt (`--settings`):** Thiết kế lại thẻ Cài đặt 3 nhóm gọn gàng, bổ sung nút **Phím tắt (37)...** truy cập thẳng vào trình gán phím tắt.

### Sửa lỗi (Fixed)
- **Xoay ghi chú 360° liên tục:** Sửa lỗi ghi chú bị nhảy sang phía đối diện khi xoay hình cha vượt quá `±90°` sau khi kéo thủ công bằng chuột; tách hệ tọa độ vị trí 360° liên tục khỏi góc chữ xuôi đọc `(-90°, +90°]` và loại bỏ sai số làm tròn tích lũy.
- **Gõ ghi chú trong Record trên Linux X11:** Tự động gọi `XGrabKeyboard` khi bật chế độ vẽ trực tiếp (và nhả ngay bằng `XUngrabKeyboard` khi tắt vẽ) kèm `XLookupString` để gõ chữ hoa/ký tự `Shift` mượt mà, không còn bị lọt phím vào terminal khởi chạy.
- **Ổn định quay video & chụp cửa sổ trên Linux X11 (Debian GNOME X11):**
  - Sửa lỗi `BadShmSeg (X_ShmGetImage)` bằng `Box<XShmSegmentInfo>` trên heap.
  - Khắc phục triệt để lỗi treo FFmpeg & `packet size 65536 < expected frame_size` bằng chế độ 1-pipe video khi tắt âm thanh, `-probesize 32 -analyzeduration 0`, bộ đệm pipe 1 MB và ghi không chặn `poll(POLLOUT)`.
  - Khôi phục chọn cửa sổ tương tác rê chuột trên Windows, Wayland và nâng cấp X11 dùng EWMH `_NET_CLIENT_LIST_STACKING` + `_GTK_FRAME_EXTENTS`.
- **Loại bỏ vệt bóng con trỏ trên vùng làm mờ:** Đảm bảo tính bất biến theo `DirtyRect` cho cả `Pixelate` và các nét `Blur` chồng nhau.

---

## [0.1.0] - 2027-01-01

Phiên bản phát hành đầu tiên của **RustShot** — công cụ chụp màn hình, chú thích trực quan và quay màn hình siêu nhẹ, đa nền tảng (**Windows & Linux**), tuân thủ kiến trúc Zero-Bloat (`166 KB` binary `release-min`, `0 MB` idle RAM, `0.0%` idle CPU).

### Tính năng mới (Added)

#### Chụp màn hình & CLI
- **Chụp màn hình đa nền tảng & đa màn hình:**
  - Windows: DXGI Desktop Duplication (kèm fallback BitBlt) và xuất PNG qua WIC (`windowscodecs.dll`).
  - Linux: tải động (`dlopen`) Wayland (`zwlr_screencopy`, `org.cinnamon.Screenshot`, KDE `spectacle -f -b -n`, và `org.freedesktop.portal.Screenshot` qua `libdbus-1.so.3` + tự dọn file tạm portal), X11 (`XShmGetImage` / `XGetImage`) và `libpng` (mã hóa & giải mã BGRA).
  - Hỗ trợ chuẩn tọa độ âm trên đa màn hình và tỷ lệ HiDPI.
- **Hỗ trợ Native Wayland toàn diện (tự động giữ XWayland/X11 làm dự phòng):**
  - **Clipboard & Đa màn hình Wayland:** Hỗ trợ clipboard thuần Wayland qua `ext_data_control_manager_v1` / `zwlr_data_control_manager_v1` (tự động dự phòng XWayland) và chụp ghép nhiều màn hình qua `zwlr_screencopy_manager_v1` + `zxdg_output_manager_v1`.
  - **Lớp phủ chụp ảnh (Overlay) thuần Wayland (`overlay_wayland.rs`):** Dùng `zwlr_layer_shell_v1` (wlroots/KDE/COSMIC) và `xdg_shell` fullscreen (GNOME/Cinnamon), hỗ trợ `wp_viewporter` HiDPI và nhập phím tiếng Việt UTF-8 qua `dlopen("libxkbcommon.so.0")`.
  - **Toàn bộ cửa sổ UI nổi & Khung quay thuần Wayland (`ui_wayland.rs`):** Cửa sổ Cài đặt (`Settings Bar`), thanh chọn chế độ (`Mode Picker`), cửa sổ ghim ảnh (`Pin Window` + cuộn chuột zoom qua `wp_viewporter`), và khung viền quay click-through (`zwlr_layer_shell_v1` + `wl_surface::set_input_region` rỗng) + thanh điều khiển quay nổi.
- **Đa chế độ chụp & Chụp riêng 1 cửa sổ đa DE/WM:**
  - Chọn vùng tương tác (`gui`), chụp toàn màn hình (`full` / `Ctrl+A`), chụp theo chỉ số màn hình (`screen [index]`), chụp riêng 1 cửa sổ (`window`).
  - Hỗ trợ bấm 1 chạm chọn cửa sổ không bật hộp thoại hệ thống trên Windows, Cinnamon (`SelectWindow` + `ScreenshotWindowById`), KDE Plasma Wayland (`spectacle -u -w -b -n`), Hyprland (`hyprctl clients -j`), Sway (`swaymsg -t get_tree`), mọi DE/WM X11 (`XGrabPointer` + `XGrabKeyboard`), và tự nhận diện khung cửa sổ thuần `#![no_std]` từ ảnh nền (`detect_window_rects`) cho GNOME Wayland.
- **Bộ phân tích CLI thủ công không phụ thuộc ngoài:** Hỗ trợ `gui`, `full`, `screen`, `window`, `setting`, `-p/--path`, `-d/--delay`, `-c/--clipboard`, `-r/--raw`, `--accept-on-select`, `--last-region`, `--lang <en|vi>`, `-v/--version`, `-h/--help`.
- **Chụp cuộn trang dài (`ScrollStitcher`):** Hỗ trợ nút **Chụp cuộn** trên thanh công cụ — tự cuộn (`SendInput` trên Windows / `libXtst` trên X11) hoặc cuộn tay mượt trên Wayland (PipeWire), tự loại trùng Header/Footer cố định và ghép thành một ảnh PNG dài duy nhất.
- **Xuất ảnh, Clipboard, Ghim ảnh đối chiếu & Tải lên Imgur:**
  - Lưu nhanh (`Ctrl+S`) và hộp thoại **Save As** gốc của hệ điều hành (`Ctrl+Shift+S`, Win32 `comdlg32` & Linux portal/dialog).
  - Sao chép PNG trực tiếp vào Clipboard (trên Linux tự động `fork()` tiến trình giữ clipboard `< 1 MB` rồi thoát tiến trình chính).
  - **Ghim ảnh nổi đối chiếu (**Pin** / `Ctrl+P`):** Luôn nổi trên mọi cửa sổ, có viền cam `1px`, cuộn chuột phóng to/thu nhỏ (`25%–400%` với `HALFTONE`/`wp_viewporter`), giữ `Ctrl + Cuộn chuột` chỉnh độ trong suốt (`25%–100%`) để đặt chồng đối chiếu, bấm đúp hoặc `0`/`R` đặt lại `100%`.
  - Tải ảnh nhanh lên **Imgur**.

#### Chú thích trực quan & Giao diện
- **Bộ công cụ chú thích SDF Anti-Aliased (`shot-core`, `#![no_std]`):** Bút chì (Pencil), Đường thẳng (Line), Mũi tên (Arrow), **Mũi tên đo kích thước `|<-- 1200 mm -->|`** (`Dimension`), Hình chữ nhật rỗng/đặc, Hình tròn/Elip, Bút dạ quang trong suốt (Highlight/Marker), **Che mờ / Redact** (`Pixelate` & `Box Blur` cho SĐT/email/địa chỉ), Đếm số thứ tự (**Counter**), và Undo/Redo (`Ctrl+Z` / `Ctrl+Y`).
- **Mũi tên, Khung & Kích thước kèm chữ liền tay:** Vẽ xong Mũi tên, Khung hoặc Mũi tên đo kích thước có thể gõ ngay lời ghi chú / số đo tiếng Việt UTF-8 mà không cần đổi công cụ.
- **Chọn, Dời, Xoay, Sửa & Xoá hình đã vẽ:** Ở chế độ `Select`, bấm chọn hình đã vẽ để kéo dời, kéo 2 chấm đầu/cuối chỉnh sửa/co giãn, xoay `±15°` (`R`/`Shift+R`), đổi màu trực tiếp, mở lại sửa chữ (`Enter` / bấm lần 2) hoặc xóa (`Delete`/`Backspace`).
- **Công cụ Văn bản (Text) nâng cao:** Hỗ trợ gõ tiếng Việt UTF-8 (Win32 GDI/IME & Linux FreeType), con trỏ I-beam nổi bật kèm khung soạn thảo, tùy chỉnh họ font (**Sans / Serif / Mono**), cỡ chữ, **Đậm (Bold)** và *Nghiêng (Italic)*.
- **Bảng chọn màu HSV 16.7 triệu màu:** Hỗ trợ chọn màu linh hoạt trực tiếp cho bút vẽ, dạ quang, hình khối và văn bản, có nút xác nhận thoát nhanh.
- **Con trỏ ngữ cảnh thông minh:** Tự đổi con trỏ SDF (Bút chì, Bút dạ quang, chữ thập), hiển thị vòng tròn vùng cọ và nhãn kích thước nét vẽ (`px`) trực tiếp trên con trỏ.
- **Giao diện nổi tối giản & Đa ngôn ngữ (`EN`/`VI`):**
  - Thiết kế lại toàn bộ 17 biểu tượng thanh công cụ + nút Lưu CTA bằng SDF sắc nét, kèm tooltip song ngữ Anh/Việt có dấu khi rê chuột.
  - Cửa sổ Cài đặt nổi gọn (`--setting`): chọn chế độ chụp mặc định, ngôn ngữ, phím tắt và thư mục lưu mặc định (`rustshot.ini`, hỗ trợ chế độ Portable).
  - Thanh chọn chế độ nhanh (`gui` / `--gui`).
- **Nhận diện thương hiệu & Giấy phép:** Bộ biểu tượng RustShot (SVG/PNG/ICO nhúng sẵn vào `.exe` qua `build.rs`, tệp `.desktop` cho Linux) và giấy phép phát hành **GNU GPL-3.0-only**.

#### Quay màn hình (MP4 / GIF + Âm thanh)
- **Khung viền Click-Through & Thanh điều khiển nổi (Milestone 1A):** Khung viền cam `#EA580C` vẽ ngoài vùng quay (chuột xuyên qua hoàn toàn, không dính viền vào video), bộ mã hóa **GIF89a + LZW** tích hợp sẵn trong `shot-core` (`#![no_std]`, không dùng crate ngoài), và trạng thái chờ `READY` cho phép chọn định dạng `MP4`/`GIF` trước khi quay.
- **Quay MP4 tăng tốc phần cứng (Milestone 1B):**
  - Windows: mã hóa H.264 MP4 phần cứng qua **Windows Media Foundation** (`IMFSinkWriter` + chuyển đổi BT.601 BGRA→NV12 căn chẵn kích thước).
  - Linux: hỗ trợ quay 30 FPS qua **PipeWire** (`org.cinnamon.Muffin.ScreenCast` v3 `RecordMonitor`, `org.gnome.Mutter.ScreenCast`, và chuẩn `org.freedesktop.portal.ScreenCast` + `OpenPipeWireRemote` kèm lưu `restore_token` `persist_mode=2` tại `~/.cache/rustshot_pw_token` để bỏ qua hộp thoại chọn màn hình từ lần quay thứ 2 trên KDE/GNOME), `zwlr_screencopy` (wlroots) và X11 `XShmGetImage`; chuẩn hóa tỷ lệ HiDPI trước `videocrop`, poll song song X11 fd + PipeWire fd (`1 MB` pipe buffer) và truyền sang `ffmpeg` (fallback mượt sang GIF tích hợp nếu thiếu `ffmpeg`).
- **Thu âm thanh tùy chọn bật/tắt bất cứ lúc nào & Đồng bộ A/V (Milestone 2+):**
  - Thêm 2 nút bật/tắt **Âm thanh hệ thống (Loa)** và **Micro** (mặc định tắt) trên thanh điều khiển nổi — cho phép bật/tắt **tự do cả trước lẫn giữa lúc đang quay** mà không cần dừng hay khởi động lại phiên quay.
  - Windows: luôn gắn luồng **AAC 128 kbps** 48 kHz stereo (chèn im lặng khi tắt tiếng) kết hợp mở/đóng tức thì **WASAPI Loopback** + **WASAPI Capture** với đồng bộ PTS chống lệch tiếng.
  - Linux: dùng 2 pipe song song (`pipe:0` video + `pipe:3` 48 kHz stereo PCM) tới `ffmpeg` kèm bộ trộn `parec` (`LinuxAudioMixer`) bật/tắt tức thì giữa lúc quay.
- **6 Hiệu ứng chuột & Vẽ / Làm mờ trực tiếp khi đang quay (`mouse_fx.rs`, `rec_ui.rs`):**
  - Dãy **6 hiệu ứng chuột** tự mở sẵn dưới nút Con trỏ khi bắt đầu quay (bấm nút Con trỏ để cất/mở lại, tất cả mặc định tắt): **Làm nổi con trỏ**, **Con trỏ to** (Mũi tên / Bàn tay chỉ, 6 màu — Windows thay trực tiếp con trỏ hệ thống kèm RAII `SPI_SETCURSORS` tự khôi phục; Linux chỉ hiện trong video), **Làm nổi cú nhấp**, **Hình con chuột HUD**, **Tiếng nhấp chuột** (tổng hợp WAV 48 kHz trong RAM), và **Kính lúp** (giữ `Ctrl` phóng to `2×`, nhả `Ctrl` rồi nhấp).
  - **Vẽ & Che mờ trực tiếp khi quay:** Nút Bút vẽ trên thanh quay hỗ trợ vẽ tự do (`PEN`), mũi tên (`ARR`), khung (`BOX`), và **làm mờ che thông tin nhạy cảm (`BLR`)** trực tiếp vào video (4 màu, `UNDO`, `CLR`).

### Thay đổi & Cải tiến (Changed)
- Chuyển hoàn toàn lớp phủ chụp màn hình sang kiến trúc **Single-Buffer + Dirty-Rect** với góc chữ L màu cam `#EA580C`, viền mảnh và nhãn kích thước trực quan.
- Thay thế vòng chọn màu cố định bằng **bảng chọn màu HSV tương tác**.
- Đổi tên binary phát hành chính thức thành `RustShot` phiên bản `0.1.0`.

### Sửa lỗi & Tối ưu (Fixed & Performance)
- **WIC PNG Pixel Format:** Khắc phục lỗi lệch stride/màu khi xuất PNG trên Windows bằng cách sử dụng `32bppBGRA` và kiểm tra định dạng pixel đã thương lượng.
- **Highlight trong suốt:** Chuyển công cụ bút dạ quang (Marker) sang render 1-pass SDF để nội dung chữ bên dưới luôn hiển thị rõ nét, không bị đè đục.
- **Tối ưu chụp BitBlt:** Loại bỏ bước zero-fill dư thừa trên buffer chụp màn hình Windows, đạt mục tiêu khởi chạy lạnh `< 15 ms`.
- **Kiểm toán toàn diện (`AUDIT_REPORT.md` & Recording Audit):**
  - Khắc phục triệt để các lỗi Critical/High/Medium/Low về COM/Win32/X11/Wayland RAII cleanup và truyền cấu hình `dim_alpha`, `hidden_buttons_mask`, `enter_uploads` từ `rustshot.ini`.
  - Chống rò rỉ COM `a_out_raw` khi khởi tạo luồng AAC thất bại một phần, chống PTS nhảy lùi trên `IMFSinkWriter`, bảo vệ `SIGPIPE` trên Linux khi pipe `ffmpeg` bị ngắt, và khóa đổi nguồn âm thanh khi không có luồng AAC đang mở.
- **Ổn định Linux Wayland / X11 thực tế (Manjaro Cinnamon, KDE Plasma 6, Debian GNOME):**
  - Sửa lỗi `SIGSEGV` khi `XCloseDisplay` gọi callback `libXext` sau `dlclose` bằng `RTLD_NODELETE` (`dl.rs`).
  - Sửa lỗi `BadShmSeg` trên XWayland bằng cách cấp phát `Box<XShmSegmentInfo>` trên heap, gọi `XSync` trước `IPC_RMID` và bẫy lỗi MIT-SHM để fallback sạch sang `XPutImage`.
  - Sửa lỗi giải mã `libpng` (`PNG_FORMAT_BGRA = 0x13`), xóa ngay file ảnh fullscreen tạm do `xdg-desktop-portal-gnome` tạo ra, và đặt thư mục lưu mặc định sang `~/Pictures` / `%USERPROFILE%\Pictures` khi `save_dir` rỗng.
  - Bổ sung đường dẫn Noto variable font (`NotoSans[wdth,wght].ttf`) và tự động quét `/usr/share/fonts` trong `freetype.rs` để thanh Settings/Mode Bar hiển thị chữ sắc nét trên KDE/Arch/Debian.
  - Ngăn `XQueryTree` của XWayland làm nhiễu danh sách cửa sổ trên Wayland và xử lý chuẩn phím `Esc` hủy sạch khi chọn cửa sổ.
  - **Sửa lỗi góc bo tròn trên Linux (Wayland & X11):** Áp dụng mặt nạ bo tròn SDF premultiplied alpha (`apply_rounded_window_mask_premul`) cho `WL_SHM_FORMAT_ARGB8888` trên Wayland và cắt bo góc bằng X11 SHAPE extension (`XShapeCombineRectangles` qua `libXext.so.6`) cho các cửa sổ nổi X11/XWayland.
  - **Cải tiến nhận diện cửa sổ trên GNOME Wayland (`detect_window_rects`):** Chuyển sang quét bước nhảy sắc 1px ở mọi hàng/cột, xếp hạng theo `độ sắc × độ dài`, khớp hướng góc bo tròn 12–16px của GTK4/Libadwaita và tinh chỉnh thu gọn mép vào viền thật (`refine_rect`) để loại bỏ bóng đổ mềm 20–30px.

### Kiến trúc & Build (Build & Tooling)
- Ghim phiên bản Rust Nightly ổn định trong `rust-toolchain.toml` (`nightly-2026-12-29` + `rust-src`) và bổ sung alias `cargo check-linux` trong `.cargo/config.toml`.
- Bổ sung bộ script tự động kiểm tra phụ thuộc, xác minh chính sách Zero-Bloat, chạy unit test và build `release-min` cho cả Windows (`scripts/build.ps1`), Linux (`scripts/build.sh`, cấp sẵn quyền thực thi `100755`, tự tìm `/sbin/ldconfig` trên Debian, kiểm tra `ffmpeg/libx264`, `libdbus-1`, `gst-launch-1.0 + pipewiresrc`, highlight cảnh báo màu ANSI kèm khung tóm tắt phụ thuộc còn thiếu) và script tự động phát hiện distro + cài đặt phụ thuộc còn thiếu trên Linux (`scripts/install-deps-linux.sh`, hỗ trợ apt/pacman/dnf/zypper/apk/xbps/eopkg/emerge Gentoo).
- Bổ sung tài liệu hướng dẫn chi tiết bằng tiếng Việt ([README.md](README.md)).

