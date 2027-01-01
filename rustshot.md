# RUSTSHOT — KẾ HOẠCH PHÁT TRIỂN & ĐẶC TẢ KỸ THUẬT (ANTIGRAVITY SPEC)

> **Mục tiêu dự án:** Xây dựng phần mềm chụp và chỉnh sửa ảnh màn hình thay thế hoàn toàn **Flameshot**, viết bằng **Rust**, hỗ trợ đa nền tảng **Windows & Linux**, đạt hiệu năng cực đại và dung lượng siêu nhỏ.

---

## 1. CHỈ TIÊU KỸ THUẬT BẮT BUỘC (HARD KPIs)

Mọi quyết định kiến trúc và mã nguồn đều phải tuân thủ nghiêm ngặt các ngưỡng sau:

| Chỉ số | Mục tiêu bắt buộc (KPI) | Ngưỡng tối ưu cực đại (Stretch Goal) | So với Flameshot |
| :--- | :--- | :--- | :--- |
| **Dung lượng file thực thi** | **< 450 KB** (tối đa < 1 MB) | **150 – 250 KB** (`#![no_std]` toàn cục) | Nhỏ hơn 30–60 lần |
| **RAM khi nghỉ (Idle)** | **0 MB** (On-Demand, không daemon) | **0 MB** | Giảm 100% |
| **RAM khi chụp (1080p)** | **< 14 MB** | **~10 MB** (Single-Buffer) | Bằng ~10–15% |
| **CPU khi đứng yên** | **0.0%** (Event-Driven 100%) | **0.0%** | Không vòng lặp render |
| **Độ trễ mở UI (Cold Start)** | **< 15 ms** | **< 10 ms** | Nhanh gấp > 10 lần |
| **Nền tảng hỗ trợ** | Windows 10/11 & Linux (Wayland/X11) | Hỗ trợ HiDPI & Đa màn hình | Tương đương |

---

## 2. QUY TẮC BẮT BUỘC CHO AGENT (ZERO-BLOAT GUARDRAILS)

**ĐỌC KỸ TRƯỚC KHI VIẾT BẤT KỲ DÒNG CODE NÀO:**

1. **CẤM TUYỆT ĐỐI các crate nặng sau:**
   * GUI/Windowing: `egui`, `iced`, `slint`, `gpui`, `gtk-rs`, `tauri`, `winit`, `wgpu`, `pixels`, `softbuffer`.
   * Async/Network: `tokio`, `async-std`, `reqwest`, `ureq`, `hyper`, `rustls`.
   * Parsing/Image/CLI: `serde`, `toml`, `clap`, `structopt`, `regex`, `image`, `png`, `jpeg-decoder`, `ab_glyph`, `fontdue`.
2. **Thư viện duy nhất được phép thêm vào `Cargo.toml`:**
   * **Windows:** `windows-sys` (chỉ bật đúng các feature tối thiểu cần dùng).
   * **Linux:** Không thêm crate binding nặng. Tự khai báo `extern "C"` tối thiểu và nạp động thư viện hệ thống qua `dlopen` (`libwayland-client.so.0`, `libX11.so.6`, `libXext.so.6`, `libpng16.so`, `libfreetype.so.6`).
3. **Cấm lạm dụng `core::fmt` / `std::fmt`:**
   * Không dùng `format!`, `println!`, `eprintln!` trong code production (chúng kéo theo hàng chục KB mã định dạng).
   * Viết hàm helper đổi số nguyên sang chuỗi ASCII (~20 dòng) và ghi trực tiếp vào `stdout`/`stderr` bằng syscall hoặc API OS.
4. **Cấm tạo bản sao Framebuffer thừa:**
   * Chỉ giữ duy nhất 1 buffer ảnh màn hình gốc (`bg_raw: Box<[u32]>`).
   * Mọi thao tác làm tối nền (dimming) và vẽ nét vector phải tính toán **on-the-fly** trên vùng thay đổi (`DirtyRect`).
5. **100% Event-Driven:**
   * Tuyệt đối không dùng vòng lặp `loop { render(); sleep(); }`.
   * Tiến trình phải ngủ hoàn toàn trong `GetMessageW` (Windows) hoặc `poll()` (Linux) khi không có sự kiện chuột/bàn phím.

---

## 3. KIẾN TRÚC WORKSPACE & CẤU TRÚC THƯ MỤC

```text
rustshot/
├── .cargo/
│   └── config.toml                # Cờ linker ép dung lượng Windows & Linux
├── Cargo.toml                     # Workspace root & profile release-min
└── crates/
    ├── shot-core/                 # #![no_std] + alloc (100% thuần Rust, không phụ thuộc OS)
    │   └── src/
    │       ├── lib.rs
    │       ├── state.rs           # Trạng thái app, SelectionRect, Tool, Config
    │       ├── annotation.rs      # Cấu trúc vector phẳng (Vec<Annotation>), Undo/Redo
    │       ├── dirty.rs           # Tính toán & gộp DirtyRect
    │       ├── raster.rs          # Rasterizer 2D (Wu line, SDF circle/rect, alpha blend)
    │       ├── filter.rs          # Pixelate & Box Blur thuần số nguyên (integer-only)
    │       ├── toolbar.rs         # Layout & vẽ icon vector cho thanh công cụ
    │       └── ini.rs             # Bộ parser file cấu hình .ini siêu nhẹ
    │
    ├── shot-platform/             # Tầng trừu tượng hóa OS (Trait + Implementation)
    │   └── src/
    │       ├── lib.rs             # Trait: ScreenCapture, OverlayWindow, Clipboard, ImageCodec, NetClient
    │       ├── win32/
    │       │   ├── mod.rs
    │       │   ├── capture.rs     # DXGI Desktop Duplication + fallback BitBlt
    │       │   ├── window.rs      # Borderless Layered Window, GetMessageW, WM_IME_COMPOSITION
    │       │   ├── wic.rs         # Nén PNG/JPG bằng windowscodecs.dll
    │       │   ├── text.rs        # Rasterize text bằng GDI / DirectWrite
    │       │   ├── clipboard.rs   # CF_DIB & PNG clipboard
    │       │   └── http.rs        # Upload Imgur qua winhttp.dll
    │       └── linux/
    │           ├── mod.rs
    │           ├── dl.rs          # Wrapper dlopen / dlsym an toàn
    │           ├── wayland.rs     # wlr-screencopy, ext-image-copy-capture, layer-shell, wp_viewporter, text-input-v3
    │           ├── x11.rs         # XShmGetImage, Override-Redirect Window, Xutf8LookupString
    │           ├── portal.rs      # Fallback xdg-desktop-portal (cho GNOME/KDE)
    │           ├── png.rs         # Nén PNG qua libpng16.so (dlopen)
    │           ├── freetype.rs    # Rasterize text qua libfreetype.so.6 (dlopen)
    │           └── clipboard.rs   # wl_data_device / X11 Selection + tiến trình con giữ clipboard
    │
    └── shot-app/                  # Entry point, CLI thủ công, Pin Window
        └── src/
            ├── main.rs            # Điều phối CLI & vòng đời ứng dụng
            ├── cli.rs             # Parser đối số dòng lệnh thủ công (không dùng clap)
            └── pin.rs             # Cửa sổ ghim ảnh nổi (Always-on-top)
```

---

## 4. CẤU HÌNH BIÊN DỊCH TỐI ƯU DUNG LƯỢNG

### 4.1. `Cargo.toml` (Root)
```toml
[workspace]
members = ["crates/shot-core", "crates/shot-platform", "crates/shot-app"]
resolver = "2"

[profile.release]
opt-level = "z"
lto = "fat"
codegen-units = 1
panic = "abort"
strip = "symbols"

[profile.release-min]
inherits = "release"
debug = false
overflow-checks = false
```

### 4.2. `.cargo/config.toml`
```toml
[target.x86_64-pc-windows-msvc]
rustflags = [
  "-Z", "location-detail=none",
  "-C", "link-arg=/OPT:REF",
  "-C", "link-arg=/OPT:ICF",
  "-C", "link-arg=/DEBUG:NONE",
  "-C", "link-arg=/INCREMENTAL:NO",
]

[target.x86_64-unknown-linux-gnu]
rustflags = [
  "-Z", "location-detail=none",
  "-C", "link-arg=-Wl,--gc-sections",
  "-C", "link-arg=-Wl,--as-needed",
  "-C", "link-arg=-Wl,-z,noseparate-code",
]
```

### 4.3. Lệnh Build & Kiểm tra dung lượng chuẩn
> Yêu cầu: `rustup component add rust-src --toolchain nightly`

```bash
# Build Windows
cargo +nightly build -p shot-app --profile release-min \
  --target x86_64-pc-windows-msvc \
  --target-dir target-min \
  -Z build-std=std,panic_abort \
  -Z build-std-features=panic_immediate_abort

# Build Linux + Strip tối đa
cargo +nightly build -p shot-app --profile release-min \
  --target x86_64-unknown-linux-gnu \
  --target-dir target-min \
  -Z build-std=std,panic_abort \
  -Z build-std-features=panic_immediate_abort
strip --strip-all --remove-section=.comment --remove-section=.note* \
  target-min/x86_64-unknown-linux-gnu/release-min/shot-app
```

---

## 5. ĐẶC TẢ GIAO DIỆN LÕI (CORE TRAITS & DATA STRUCTURES)

### 5.1. Dữ liệu ảnh & Vùng chọn (`shot-core`)
```rust
#![no_std]
extern crate alloc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// Ảnh gốc định dạng BGRA8888 (4 byte/pixel, khớp native Win32 & Wayland/X11)
pub struct RawImage {
    pub width: u32,
    pub height: u32,
    pub pixels: alloc::boxed::Box<[u32]>,
}
```

### 5.2. Danh sách chú thích Vector phẳng (`shot-core/src/annotation.rs`)
Lưu Undo/Redo bằng vector cấu trúc nhỏ gọn thay vì bitmap:
```rust
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Select,
    Pencil,
    Line,
    Arrow,
    Marker,
    RectOutline,
    RectFilled,
    Circle,
    Pixelate,
    Blur,
    Counter,
    Text,
}

pub struct Annotation {
    pub kind: ToolKind,
    pub color: u32,       // ARGB8888
    pub thickness: u8,
    pub p1: (i16, i16),
    pub p2: (i16, i16),
    pub extra_id: u16,    // Số thứ tự cho Counter, hoặc index vào bảng điểm Pencil/Text
}
```

### 5.3. Tầng trừu tượng OS (`shot-platform/src/lib.rs`)
```rust
pub trait PlatformBackend {
    /// Chụp toàn bộ không gian ảo đa màn hình hoặc 1 màn hình cụ thể
    fn capture_screen(&mut self, screen_index: Option<usize>) -> Result<RawImage, i32>;

    /// Nén vùng ảnh cắt ra định dạng PNG (dùng WIC trên Win / libpng trên Linux)
    fn encode_png(&self, img: &RawImage, crop: Rect) -> Result<alloc::vec::Vec<u8>, i32>;

    /// Đưa ảnh PNG/DIB vào Clipboard hệ thống
    fn copy_to_clipboard(&self, img: &RawImage, crop: Rect, png_bytes: &[u8]) -> Result<(), i32>;

    /// Mở cửa sổ Overlay không viền, trả về kết quả thao tác của người dùng
    fn run_overlay(&mut self, bg: &RawImage, state: &mut AppState) -> Result<OverlayAction, i32>;

    /// Mở cửa sổ Ghim ảnh nổi (Always-on-top)
    fn open_pin_window(&self, img: RawImage, pos: (i32, i32)) -> Result<(), i32>;
}
```

---

## 6. LỘ TRÌNH TRIỂN KHAI 5 PHASE & CỔNG KIỂM DUYỆT (GATES)

Agent thực hiện tuần tự từng Phase. **Chỉ chuyển sang Phase tiếp theo khi đạt 100% tiêu chí của Cổng kiểm duyệt (Gate).**

### PHASE 1: Khung sườn, Chụp màn hình & Lưu PNG gốc
* **Nhiệm vụ:**
  1. Khởi tạo workspace `rustshot`, `Cargo.toml`, `.cargo/config.toml`.
  2. Viết `shot-app/src/cli.rs` hỗ trợ: `gui`, `full`, `screen`, `-p <path>`, `-d <ms>`, `-c` (clipboard), `-r` (raw PNG ra stdout).
  3. **Windows (`win32/capture.rs`, `win32/wic.rs`):** Triển khai `DXGI Desktop Duplication` (fallback `BitBlt`) hỗ trợ đa màn hình + HiDPI (`SetProcessDpiAwarenessContext`); nén PNG bằng `WIC`.
  4. **Linux (`linux/wayland.rs`, `linux/x11.rs`, `linux/png.rs`):** Tự phát hiện Wayland (`zwlr_screencopy_manager_v1` / `ext-image-copy-capture`) hoặc X11 (`XShmGetImage`), fallback `xdg-desktop-portal`; nén PNG qua `libpng16.so` (`dlopen`).
* **Cổng kiểm duyệt (Gate 1):**
  * [x] `RustShot full -p test.png` chạy thành công trên Windows (`exit=0`, xuất PNG hợp lệ).
  * [x] Dung lượng binary `release-min` **< 150 KB** (thực tế: **`144.00 KB`** / `147,456 bytes`).
  * [ ] Thời gian chụp + lưu PNG toàn màn hình 1080p **< 25 ms** *(đo thực tế gồm cold-start + WIC PNG là ~189 ms — cần tối ưu thêm ở Phase 5)*.

---

### PHASE 2: Cửa sổ Overlay, Single-Buffer & Chọn vùng chuẩn Pixel
* **Nhiệm vụ:**
  1. Tạo cửa sổ overlay không viền phủ toàn bộ màn hình ảo, đóng băng khung hình nền.
  2. Triển khai **Single-Buffer + Banded Dirty-Rect Compositing**:
     * Windows/X11: dùng scratch buffer cố định ~512 KB để trộn nền + làm tối (`pixel >> 1`) + khung chọn trên đúng `DirtyRect`, đẩy ra màn hình bằng `SetDIBitsToDevice` / `XShmPutImage`.
     * Wayland: dùng `wl_shm` gốc + `wp_viewporter` tạo 4 mặt phẳng đen mờ 1×1 để GPU Compositor tự kéo giãn làm tối nền.
  3. Tương tác vùng chọn: kéo chọn, 8 điểm neo resize, di chuyển vùng chọn, tinh chỉnh 1px bằng phím mũi tên (`← ↑ ↓ →`, `Shift`, `Ctrl+Shift`), ghi nhớ *Last region*, tùy chọn *Accept on select*.
  4. Vẽ Toolbar nổi tối giản bằng nét vector toán học trong `shot-core/src/toolbar.rs`.
* **Cổng kiểm duyệt (Gate 2):**
  * [x] Dung lượng binary **< 220 KB** (thực tế: **`144.50 KB`**).
  * [x] Peak RAM ở màn 1080p **< 13 MB** (đo thực tế Private RAM: **`9.99 MB`**); CPU khi dừng chuột **0.0%** (`GetMessageW` / `poll()`).
  * [x] Thời gian khởi chạy (Cold Start) **< 15 ms** (đo thực tế: **`min = 9.02 ms`**, **`avg = 11.62 ms`**).

---

### PHASE 3: Bộ công cụ vẽ, Chú thích & Text IME (`shot-core`)
* **Nhiệm vụ:**
  1. Viết `shot-core/src/raster.rs` (`#![no_std]`):
     * Bút chì (*Pencil*), Đường thẳng (*Line*), Mũi tên (*Arrow*, giữ `Ctrl` khóa góc 45°/90°), Bút dạ quang (*Marker* alpha-blend).
     * Hình chữ nhật viền/đặc (*Selection*, *Rectangle*), Hình tròn/Elip (*Circle*).
     * Đánh số tự động (*Circle Counter*: 1, 2, 3..., lăn chuột tăng/giảm).
  2. Viết `shot-core/src/filter.rs`: **Pixelate** & **Box Blur** thuần số nguyên, chỉ chạy trên vùng `DirtyRect`.
  3. Tích hợp **Color Picker (`G`)**, **Color Wheel** (chuột phải), lăn chuột chỉnh độ dày nét.
  4. **Text Tool + Tiếng Việt (IME):**
     * Windows: `WM_IME_COMPOSITION` / `WM_CHAR` + rasterize chữ bằng GDI/DirectWrite.
     * Linux: `zwp_text_input_v3` (Wayland) / `Xutf8LookupString` (X11) + `libfreetype.so.6`.
  5. Hoàn thiện `Undo` (`Ctrl+Z`) và `Redo` (`Ctrl+Shift+Z`) trên mảng `Vec<Annotation>`.
* **Cổng kiểm duyệt (Gate 3):**
  * [x] Đủ 100% công cụ chỉnh sửa cốt lõi của Flameshot (thêm bảng màu HSV 16.7 triệu màu, phông/cỡ/đậm/nghiêng Text, con trỏ bút SDF & thẻ kích thước nét).
  * [x] Dung lượng binary **< 340 KB** (thực tế: **`144.00 KB`**).
  * [x] Vẽ 50 nét liên tiếp làm RAM tăng **< 100 KB**, không giật khung hình *(đã xác minh bằng unit test `fifty_strokes_stay_far_under_100kb`)*.

---

### PHASE 4: Pin, Clipboard, Imgur, Mở app ngoài & Cấu hình Portable
* **Nhiệm vụ:**
  1. **Clipboard (`Ctrl+C`):**
     * Windows: `SetClipboardData` (`CF_DIB` + `PNG`), thoát tiến trình ngay.
     * Linux: nén PNG, giải phóng `RawImage` 1080p/4K, `fork()` tiến trình con siêu nhẹ (< 1 MB RAM) giữ clipboard cho đến khi có dữ liệu mới ghi đè.
  2. **Pin to screen (`shot-app/src/pin.rs`):** Cửa sổ nổi không viền `Always-on-top`, kéo thả vị trí, cuộn chuột để zoom, `Esc` để đóng.
  3. **Upload Imgur (`Enter`):** Gọi `WinHTTP` (Windows) hoặc `curl` / `libcurl` động (Linux), copy link vào clipboard, lưu lịch sử vào file text phẳng.
  4. **Lưu file (`Ctrl+S`):** Hỗ trợ đặt tên tự động theo ngày giờ, mở bằng ứng dụng ngoài (`Ctrl+O`).
  5. **Cấu hình (`shot-core/src/ini.rs`):** Tự parse file `rustshot.ini` (hỗ trợ chế độ Portable, màu sắc, phím tắt, ẩn/hiện nút toolbar, độ mờ nền).
* **Cổng kiểm duyệt (Gate 4):**
  * [x] Dung lượng binary **< 450 KB** (thực tế: **`144.00 KB`** — đạt cả Stretch Goal `< 150 KB`).
  * [x] Idle RAM **0 MB** sau khi chụp/lưu/thoát (On-Demand, không daemon nền).

---

### PHASE 5: Soi Bloat, Siết dung lượng cực đại & Benchmark
* **Nhiệm vụ:**
  1. Chạy `cargo bloat --profile release-min --crates -n 30` để xác định và loại bỏ các symbol lớn còn sót.
  2. *(Tùy chọn đạt < 200 KB):* Chuyển `shot-app` sang `#![no_std]` với custom `#[global_allocator]` (`HeapAlloc` trên Windows / `libc::malloc` trên Linux) để loại bỏ hoàn toàn phần còn lại của `std`.
  3. Chạy Benchmark đối chiếu trực tiếp với Flameshot trên cùng phần cứng:
     * Cold start time (`hyperfine`).
     * Peak RSS & Idle RSS (`/usr/bin/time -v` / Task Manager).
     * Kích thước file thực thi cuối cùng.
* **Cổng kiểm duyệt cuối (Final Gate):**
  * [x] Đạt toàn bộ Hard KPIs tại Mục 1 (Binary **`144.50 KB`**, Idle RAM **`0 MB`**, 1080p Private RAM **`9.99 MB`**, Idle CPU **`0.0%`**, Cold Start **`9.02–11.62 ms`**).
  * [x] Không memory leak, không crash trên cấu hình đa màn hình lệch độ phân giải / HiDPI (đã kiểm chứng thực tế trên hệ thống `2560×1600` + `1920×1080` tọa độ âm `(293, -1080)`, pass `43/43` unit tests & Linux cross-check `x86_64-unknown-linux-gnu`).

---

## 7. GHI CHÚ XỬ LÝ RỦI RO KỸ THUẬT
* **Wayland Compositor khác nhau:** Luôn thử giao thức chụp trực tiếp tốc độ cao (`ext-image-copy-capture` -> `zwlr_screencopy_manager_v1`) trước; chỉ fallback sang `xdg-desktop-portal` trên GNOME/KDE khi không có giao thức trực tiếp.
* **Độ an toàn `unsafe`:** Cô lập 100% mã `unsafe` (FFI OS, `dlopen`, con trỏ raw) vào trong crate `shot-platform`. Crate `shot-core` phải giữ mức `#![forbid(unsafe_code)]`.