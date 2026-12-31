# RustShot — Báo cáo Kiểm toán Kỹ thuật Toàn diện (Read-Only Deep Audit)

> **Phạm vi kiểm toán:** Toàn bộ workspace `shot-core`, `shot-platform`, `shot-app` đối chiếu với `rustshot.md` và `AGENTS.md`.
> **Trạng thái mã nguồn:** Chỉ đọc (chưa chỉnh sửa bất kỳ file nguồn nào).

---

## 1. Tổng quan KPI & Phân tích Binary Bloat

### 1.1. Phân tích PE Sections (`target-min/x86_64-pc-windows-msvc/release-min/shot-app.exe`)

| Thành phần | Dung lượng | Ghi chú |
| :--- | ---: | :--- |
| **Tổng dung lượng file thực thi** | **83,456 B (81.50 KB)** | Đạt tất cả Gate (Phase 1–4 `< 450 KB`) & vượt Stretch Goal (`150–250 KB`) |
| `.text` (mã máy) | 66,456 B (raw 66,560 B) | Chiếm ~79.7% binary |
| `.rdata` (hằng số, bảng vtable, import) | 12,262 B (raw 12,288 B) | Chiếm ~14.7% binary |
| `.pdata` (bảng unwind x64) | 2,088 B (raw 2,560 B) | Chiếm ~3.1% binary |
| `.data` | 464 B (raw 512 B) | Rất nhỏ |
| `.reloc` | 100 B (raw 512 B) | Rất nhỏ |

* **Kiểm tra chuỗi symbol bloat:** `core::fmt`: **0**, `std::fmt`: **0**, `panicking`: **0**.
* **Static DLL imports:** Chỉ 4 thư viện hệ thống tối thiểu (`KERNEL32`, `USER32`, `GDI32`, `OLE32`). Toàn bộ `dxgi`, `d3d11`, `winhttp`, `imm32`, `shell32` đều được nạp động qua `LoadLibraryA`.
* **Ghi chú công cụ:** `cargo-bloat` và `llvm-objdump` chưa được cài trong môi trường hiện tại; phần phân tích PE section và symbol chuỗi được đọc trực tiếp từ binary `release-min`.

### 1.2. Các điểm có thể siết dung lượng thêm (Phase 5)
* `crates/shot-app/src/main.rs` (dòng `22–98`, `189`, `367`) đang dùng `std::fs::read`, `std::fs::read_to_string`, `std::env::args`, `std::env::var`, `std::env::current_exe`. Thay bằng helper OS-native + chuyển `shot-app` sang `#![no_std]` với custom `#[global_allocator]` (`HeapAlloc` / `malloc`) có thể giảm thêm ~20–30 KB `.text`.
* `crates/shot-platform/Cargo.toml` bật `Win32_System_Performance` (`monotonic_micros` trong `win32/mod.rs`), hiện chưa được `shot-app` gọi (linker `/OPT:REF` đã loại khỏi binary, nhưng có thể bỏ khỏi `Cargo.toml` nếu không dùng cho benchmark nội bộ).

---

## 2. Danh sách Vấn đề Xếp hạng theo Mức độ Nghiêm trọng (Severity)

### CRITICAL (Nghiêm trọng — Nguy cơ UB / crash bộ nhớ)

#### [C-1] Có thể đọc vượt biên bộ nhớ (UB) trong DXGI khi màn hình xoay dọc (90°/270°) hoặc kích thước texture lệch `DesktopCoordinates`
* **Vị trí:** `crates/shot-platform/src/win32/capture.rs:540-559`
* **Phân tích:** `capture_dxgi_output` tính `copy_w = overlap.w`, `copy_h = overlap.h` từ `DXGI_OUTPUT_DESC::desktop_coordinates`, rồi đọc trực tiếp `src_base.add((src_y + row) * src_pitch + src_x * 4)` mà **không kiểm tra** `src_x + copy_w <= tex_desc.width` và `src_y + copy_h <= tex_desc.height`, cũng không kiểm tra `desc.rotation` (`DXGI_MODE_ROTATION_ROTATE90` / `270`). Khi màn hình đặt dọc, chiều rộng/cao của staging texture có thể đảo so với `desktop_coordinates` dẫn đến đọc ngoài vùng nhớ `mapped.p_data` (Undefined Behavior).
* **Cách khắc phục:** Kiểm tra `desc.rotation == 1` (`DXGI_MODE_ROTATION_IDENTITY`) trước khi chạy nhánh DXGI (nếu xoay thì fallback thẳng sang `BitBlt` vốn tự xử lý xoay của DWM), đồng thời kẹp `copy_w = copy_w.min(tex_desc.width as usize - src_x)` và `copy_h = copy_h.min(tex_desc.height as usize - src_y)` trước vòng lặp copy.

#### [C-2] Gọi hàm C variadic `curl_easy_setopt` qua chữ ký non-variadic trên Linux
* **Vị trí:** `crates/shot-platform/src/linux/http.rs:23-24`, `59-60`
* **Phân tích:** Trong C ABI, `curl_easy_setopt(CURL*, CURLoption, ...)` là hàm **variadic**. Khai báo `type CurlEasySetoptPtrFn = unsafe extern "C" fn(*mut c_void, c_int, *const c_void) -> c_int` là không đúng chuẩn C ABI (trên SysV x86_64 thường chạy được nhờ thanh ghi số nguyên nhưng theo chuẩn Rust/C vẫn là UB khi gọi variadic bằng chữ ký non-variadic).
* **Cách khắc phục:** Đổi sang `type CurlEasySetoptFn = unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int;` (Rust hỗ trợ gọi `unsafe extern "C" fn(..., ...)` trực tiếp).

---

### HIGH (Cao — Ảnh hưởng trực tiếp KPI, tính năng cốt lõi & tương thích đa nền tảng)

#### [H-1] Linux Wayland thuần (không có XWayland) chưa hoàn thiện luồng chụp trực tiếp, overlay và clipboard
* **Vị trí:**
  * `crates/shot-platform/src/linux/wayland.rs:178-183`
  * `crates/shot-platform/src/linux/portal.rs:11-15`
  * `crates/shot-platform/src/linux/overlay_wayland.rs:46-66`
  * `crates/shot-platform/src/linux/clipboard.rs:106-126`
  * `crates/shot-platform/src/linux/pin.rs:202`
* **Phân tích:**
  * `wayland.rs` mới dừng ở bước dò global `zwlr_screencopy_manager_v1` / `ext_image_copy_capture_manager_v1` trên `wl_registry` rồi chuyển xuống `portal::capture_portal`, và `portal.rs` đang trả `ERR_UNSUPPORTED`.
  * `overlay_wayland.rs` tính 4 hình chữ nhật làm tối `compute_dim_curtains` nhưng trả `ERR_UNSUPPORTED` để fallback về `overlay_x11.rs`.
  * `clipboard.rs` và `pin.rs` hiện mới hỗ trợ X11, chưa có nhánh `wl_data_device` / `zwlr_data_control_manager_v1` và `zwlr_layer_shell_v1`.
* **Cách khắc phục:** Hoàn thiện bind `zwlr_screencopy_manager_v1` + `memfd_create`/`wl_shm_pool` trong `wayland.rs`, triển khai D-Bus `org.freedesktop.portal.Screenshot` trong `portal.rs` (GNOME/KDE), và triển khai `zwlr_layer_shell_v1` + `wp_viewporter` 4 mặt phẳng 1×1 trong `overlay_wayland.rs`.

#### [H-2] Nhập tiếng Việt (IME / UTF-8) trên Linux X11 chưa hoạt động do dùng `XLookupString` thay vì `Xutf8LookupString`
* **Vị trí:** `crates/shot-platform/src/linux/overlay_x11.rs:254-255`, `307`, `412-427`
* **Phân tích:** `XLookupString` chỉ giải mã Latin-1/ASCII và không qua Input Method (`XIM`/`IBus`/`Fcitx5`). Do đó gõ tiếng Việt có dấu (ví dụ `"Tiếng Việt"`) trên X11 sẽ bị mất dấu hoặc rỗng.
* **Cách khắc phục:** Mở `XOpenIM` + `XCreateIC` (`XNInputStyle = XIMPreeditNothing | XIMStatusNothing`) và dùng `Xutf8LookupString` (tải động từ `libX11.so.6`) để nhận chuỗi UTF-8 hoàn chỉnh từ IBus/Fcitx5.

#### [H-3] Độ trễ chụp 1 lần (CLI one-shot) trên Windows là ~213 ms (vượt ngưỡng `< 25 ms` của Gate 1)
* **Vị trí:** `crates/shot-platform/src/win32/capture.rs:195-199`, `crates/shot-platform/src/win32/wic.rs:116-119`
* **Phân tích:**
  1. Ở chế độ chụp one-shot (`full`/`screen`), `capture_screen` luôn gọi `capture_dxgi` trước → nạp `dxgi.dll` + `d3d11.dll` + khởi tạo `D3D11CreateDevice` (~90–120 ms) + chờ `AcquireNextFrame(16)` đến 2 lần, rồi nếu màn hình tĩnh (`last_present_time == 0`) lại fallback về `BitBlt` (chỉ mất ~5–10 ms).
  2. WIC PNG encoder dùng bộ lọc nén mặc định (`WICPngFilterAdaptive` thử cả 5 bộ lọc PNG cho từng dòng quét), tốn thêm ~100 ms trên ảnh 1080p/1600p.
* **Cách khắc phục:** Cho phép dùng nhanh `BitBlt` cho one-shot (hoặc giữ DXGI cho phiên có GPU frame sẵn với timeout ngắn hơn) và truyền `IPropertyBag2` với `FilterOption = WICPngFilterNone` hoặc `WICPngFilterSub` vào `IWICBitmapFrameEncode::Initialize` để cắt thời gian nén PNG xuống `< 15–20 ms`.

#### [H-4] X11 Clipboard không hỗ trợ giao thức `INCR` cho ảnh PNG lớn (> XMaxRequestSize)
* **Vị trí:** `crates/shot-platform/src/linux/clipboard.rs:206-215`
* **Phân tích:** `XChangeProperty` đẩy toàn bộ `payload` (`image/png`) trong một gói X11 duy nhất. Với ảnh màn hình 1080p/4K có dung lượng PNG lớn hơn giới hạn request của X server (~256 KB – 4 MB), X11 sẽ trả `BadLength` và thao tác dán ảnh bị thất bại âm thầm. Ngoài ra cần dùng kỹ thuật **double-fork** để tránh zombie nếu tiến trình cha không thoát ngay (ví dụ sau `copy_text_to_clipboard` trong `Upload`).
* **Cách khắc phục:** Kiểm tra kích thước `payload` so với `XExtendedMaxRequestSize` / `XMaxRequestSize`; nếu vượt ngưỡng thì trả `INCR` atom và chia nhỏ dữ liệu theo chunk `64 KB` khi nhận `PropertyNotify`. Thực hiện double-fork (con 1 fork con 2 rồi `_exit(0)`, cha gọi `waitpid(pid1)`).

---

### MEDIUM (Trung bình — Thiếu sót cấu hình, hiệu năng phụ hoặc edge case)

#### [M-1] `AppConfig::dim_alpha` và `AppConfig::hidden_buttons_mask` đã được parse trong `ini.rs` nhưng chưa áp dụng vào render/hit-test
* **Vị trí:**
  * `crates/shot-core/src/ini.rs:14`, `18`, `60-85`
  * `crates/shot-core/src/compositor.rs:14-16`
  * `crates/shot-core/src/toolbar.rs:201-244`
* **Phân tích:** Người dùng cấu hình `dim_alpha` hoặc `hide_buttons` trong `rustshot.ini` sẽ không thấy tác dụng vì `compositor.rs` luôn dùng `dim_pixel` cố định 50% (`px >> 1`) và `toolbar.rs` luôn vẽ/hit-test đủ 18 nút.
* **Cách khắc phục:** Truyền `dim_alpha` và `hidden_buttons_mask` vào `OverlayConfig`/`AppState`, dùng công thức dịch bit nguyên `(channel * (255 - dim_alpha)) >> 8` khi `dim_alpha != 128`, và lọc nút ẩn trong `toolbar_rect`, `hit_test`, `render_toolbar_band`.

#### [M-2] `bake_annotations_for_export` có thể cấp phát tạm lớn nếu có nét `Blur` phủ toàn màn 4K
* **Vị trí:** `crates/shot-core/src/raster.rs:78-93`, `crates/shot-core/src/filter.rs:74`
* **Phân tích:** Khi đang mở overlay, `apply_box_blur_band` luôn chạy trên dải `band <= 512 KB` nên `tmp` bị chặn `<= 512 KB`. Nhưng khi xuất PNG (`bake_annotations_for_export`), `render_annotations_band` được gọi trên toàn bộ `vis` cùng lúc; nếu người dùng vẽ `Blur` phủ kín vùng 4K, `vec![0u32; vw * vh]` trong `filter.rs:74` sẽ cấp phát tạm ~33 MB.
* **Cách khắc phục:** Trong `apply_box_blur_band`, nếu `vw * vh > SCRATCH_BUF_PIXELS`, xử lý theo dải ngang có gối biên `r` dòng (overlap `radius` rows) để giữ RAM tạm luôn `< 1 MB`.

#### [M-3] `overlay_x11.rs` đang dùng `XPutImage` thay vì `XShmPutImage`
* **Vị trí:** `crates/shot-platform/src/linux/overlay_x11.rs:302`, `356-368`
* **Phân tích:** Doc comment ở đầu file ghi `XShmPutImage`, nhưng mã thực tế gọi `XPutImage` qua socket X11, tốn thêm 1 lần sao chép qua IPC khi kéo vùng chọn nhanh trên màn hình độ phân giải cao.
* **Cách khắc phục:** Nạp động `libXext.so.6` (`XShmCreateImage`, `XShmAttach`, `XShmPutImage`, `XShmDetach`) tương tự `linux/x11.rs`, giữ 1 vùng SHM cố định `512 KB`, fallback về `XPutImage` nếu MIT-SHM không khả dụng.

#### [M-4] `libpng16` chưa đăng ký custom error handler (`png_set_error_fn` / `setjmp`)
* **Vị trí:** `crates/shot-platform/src/linux/png.rs:79-85`
* **Phân tích:** Khi truyền `ptr::null_mut()` cho `error_fn` trong `png_create_write_struct`, nếu `libpng` gặp lỗi nội bộ (ví dụ hết RAM), `libpng` sẽ gọi `longjmp` lên jump buffer chưa khởi tạo hoặc gọi `abort()`.
* **Cách khắc phục:** Đăng ký `png_set_error_fn` (hoặc dùng `setjmp` qua `png_set_longjmp_fn`) để trả `Err(err::ERR_ENCODE_FAILED)` an toàn thay vì crash tiến trình.

#### [M-5] `win32/pin.rs` không gọi `SetForegroundWindow`/`SetFocus` khi mở cửa sổ ghim
* **Vị trí:** `crates/shot-platform/src/win32/pin.rs:123-124`
* **Phân tích:** Sau khi nhấn `Ctrl+P`, cửa sổ Pin xuất hiện nhưng có thể chưa nhận focus bàn phím; người dùng bấm `Esc` ngay lập tức sẽ không đóng được cho đến khi click vào cửa sổ Pin trước.
* **Cách khắc phục:** Gọi `SetForegroundWindow(hwnd); SetFocus(hwnd);` ngay sau `ShowWindow(hwnd, SW_SHOW)`.

#### [M-6] `win32/capture.rs::enumerate_monitors` gán cứng `scale_milli = 1000`
* **Vị trí:** `crates/shot-platform/src/win32/capture.rs:142`
* **Phân tích:** Nhờ `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`, ảnh chụp và tọa độ vẫn chuẩn pixel vật lý kể cả với HiDPI phân số (125%, 150%, 175%). Tuy nhiên trường `MonitorInfo::scale_milli` luôn bằng `1000`, chưa phản ánh tỷ lệ DPI thực của từng màn hình nếu sau này cần co giãn kích thước toolbar theo DPI.
* **Cách khắc phục:** Nạp động `GetDpiForMonitor` từ `shcore.dll` (fallback 96 DPI) và tính `scale_milli = (dpi * 1000) / 96`.

---

### LOW (Thấp — Tinh chỉnh vệ sinh mã nguồn & nhất quán tài liệu)

#### [L-1] Sai lệch phím tắt Imgur so với `rustshot.md` (`Ctrl+U` vs `Enter`)
* **Vị trí:** `crates/shot-core/src/state.rs:495-525`
* **Phân tích:** `rustshot.md` ghi `Upload Imgur (Enter)`, trong khi `state.rs` gán `Enter` cho `Save` và `Ctrl+U` cho `Upload` (an toàn hơn để tránh vô tình upload ảnh nhạy cảm lên mạng). Cần ghi chú rõ trong tài liệu hoặc cho phép cấu hình trong `rustshot.ini`.

#### [L-2] `win32/window.rs` nạp/giải phóng `imm32.dll` mỗi lần nhận `WM_IME_COMPOSITION`
* **Vị trí:** `crates/shot-platform/src/win32/window.rs:154-194`
* **Phân tích:** Không rò rỉ handle (vì có `FreeLibrary`), nhưng gọi `LoadLibraryA`/`FreeLibrary` lặp lại mỗi ký tự gõ tiếng Việt gây overhead không cần thiết. Có thể nạp 1 lần khi mở `OverlayCtx` và giải phóng trong `Drop`.

#### [L-3] Trường `WriteCtx::get_io_ptr` thừa và `static GET_IO_PTR` trong `linux/png.rs`
* **Vị trí:** `crates/shot-platform/src/linux/png.rs:36-62`, `96-100`
* **Phân tích:** `ctx.get_io_ptr` không được dùng (`let _ = ctx.get_io_ptr;`) vì callback đang đọc qua `static GET_IO_PTR`. Có thể bỏ trường thừa trên `WriteCtx` để code sạch hơn.

#### [L-4] Kiểm tra xác nhận các hạng mục ĐẠT CHUẨN (Không có lỗi)
* **Event-Driven 100% (`0.0%` idle CPU):** Đã xác minh không có vòng lặp polling 60/144Hz ở bất kỳ crate nào — Windows ngủ trong `GetMessageW` (`win32/window.rs:134`, `win32/pin.rs:127`); Linux ngủ trong `poll(..., -1)` (`linux/overlay_x11.rs:457`, `linux/pin.rs:351`, `linux/clipboard.rs:230`).
* **Single-Buffer + Dirty-Rect:** `shot-core` chỉ giữ 1 `RawImage` duy nhất, không clone framebuffer khi mở overlay, mọi thao tác trộn nền + vẽ nét + filter trong overlay chạy gọn trong `SCRATCH_BUF_PIXELS = 131_072` (`512 KB`).
* **`shot-core` isolation:** Giữ vững `#![no_std]`, `extern crate alloc`, `#![forbid(unsafe_code)]`, 0 dependency ngoài.
* **Giải phóng tài nguyên & RAII:** `ComPtr`, `ComGuard`, `WindowClassGuard`, `PinGuard`, `DynLib`, GDI handles (`DeleteObject`, `DeleteDC`, `ReleaseDC`), X11/SHM (`XShmDetach`, `shmdt`, `shmctl(IPC_RMID)`, `XDestroyWindow`, `XFreeGC`, `XCloseDisplay`) đều được dọn dẹp đúng đường dẫn lỗi.
* **Linux clipboard RAM `< 1 MB`:** `crates/shot-app/src/main.rs:157` đã gọi `drop(img)` giải phóng hoàn toàn `RawImage` trước khi `copy_png_bytes_to_clipboard` thực hiện `fork()`.

