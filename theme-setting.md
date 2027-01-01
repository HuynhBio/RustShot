# RUSTSHOT — ĐẶC TẢ THANH CÀI ĐẶT TỐI GIẢN (MINIMAL SETTINGS BAR — ANTIGRAVITY SPEC)

> **Mục tiêu:** Thay thế cửa sổ Settings dạng hộp thoại truyền thống bằng **Thanh cài đặt ngang nổi (Floating Minimal Bar)** một hàng duy nhất, không có thanh tiêu đề OS, không chữ "RustShot Settings", đồng bộ 100% với ngôn ngữ thiết kế của thanh công cụ Overlay và Logo RustShot.
>
> **Ràng buộc Zero-Bloat:** Tự vẽ 100% bằng các hàm SDF/rasterizer sẵn có trong `shot-core` (`#![no_std]` + `alloc`) kết hợp cửa sổ không viền (borderless) trong `shot-platform`. **Không thêm crate GUI**, **100% Event-Driven (0.0% CPU khi đứng yên)**, dung lượng binary tăng thêm **< 6 KB**.

---

## 1. TỔNG QUAN CỬA SỔ & KÍCH THƯỚC (WINDOW GEOMETRY)

* **Kiểu cửa sổ:** Không viền (`WS_POPUP` trên Windows; `xdg_toplevel` / `layer-shell` không viền trên Linux), bo góc `radius = 12px`, luôn nổi (`Topmost`), căn giữa màn hình khi mở.
* **Kéo di chuyển cửa sổ (Window Drag):** Người dùng có thể giữ chuột trái vào **Logo** hoặc bất kỳ khoảng trống nào trên nền thanh để kéo di chuyển thanh cài đặt (`WM_NCHITTEST` -> `HTCAPTION` trên Windows / `xdg_toplevel_move` trên Linux).
* **Kích thước chuẩn (ở `dpi_scale = 1.0`):**
  * Chiều cao tổng thể: `52px`.
  * Chiều rộng tổng thể: Tự tính theo nội dung (khoảng `760px – 800px`).
  * Padding ngoài: `10px` (trái/phải), `10px` (trên/dưới).
  * Khoảng cách giữa các nhóm ngăn cách bởi Divider: `10px` mỗi bên.
  * Màu nền: `#181A1F` (`0xF5181A1F`), viền mảnh `1px` màu `#32363F` (`0xFF32363F`).

---

## 2. BỐ CỤC CHI TIẾT TỪ TRÁI SANG PHẢI (5 NHÓM)

Tất cả các thành phần căn giữa theo trục dọc (`center_y = 26px`), chiều cao chuẩn của các control là `32px`:

### Nhóm 1: Biểu tượng nhận diện (Brand Mark)
* **Logo RustShot (Icon-only):** Kích thước `26×26 px` (vẽ bằng vector bánh răng + 6 lá màn trập cam `#EA580C` hoặc tái sử dụng hàm vẽ logo gọn nhẹ).
* **Hành vi:** Không có chữ đi kèm. Giữ chuột để kéo di chuyển cửa sổ.

*(Vạch ngăn cách `Divider 1`: rộng `1px`, cao `22px`, màu `#2D313A`)*

### Nhóm 2: Cụm chọn Chế độ chụp mặc định (Segmented Mode Icons)
Thay thế dropdown chữ dài dòng bằng 1 khung bo góc (`radius = 8px`, cao `32px`, nền `#111317`, viền `1px` `#2D313A`, padding `2px`) chứa **3 nút icon (`30×28 px`, bo góc `6px`)**:
1. **Region / Interactive GUI:** Icon 4 góc chữ L chọn vùng (`16×16`).
2. **Fullscreen:** Icon màn hình máy tính (`16×16`).
3. **Active Window:** Icon cửa sổ ứng dụng có thanh tiêu đề + 3 chấm nhỏ (`16×16`).
* **Trạng thái:**
  * *Đang chọn (Active):* Nền `#EA580C` 20% (`0x33EA580C`), icon màu `#EA580C`.
  * *Mặc định (Idle):* Nền trong suốt, icon `#9CA3AF`.
  * *Hover:* Nền `#282C34`, icon `#FFFFFF`.

### Nhóm 3: Chọn Ngôn ngữ (Compact Language Pill)
* **Kích thước:** `68×32 px`, bo góc `8px`, nền `#1E2128`, viền `1px` `#32363F`.
* **Nội dung:** Icon quả địa cầu (`14×14`, màu `#9CA3AF`) + mã ngôn ngữ ngắn gọn (`EN` / `VI`, chữ trắng `#E5E7EB`) + mũi tên nhỏ `v` (`8×8`).
* **Hành vi:** Click để chuyển nhanh giữa các ngôn ngữ hỗ trợ (`EN` ↔ `VI`) hoặc bật danh sách xổ xuống tối giản ngay bên dưới nút.

*(Vạch ngăn cách `Divider 2`: rộng `1px`, cao `22px`, màu `#2D313A`)*

### Nhóm 4: 3 Ô Phím tắt chụp (Hotkey Capture Pills)
Khoảng cách giữa các ô: `8px`. Mỗi ô là một pill bo góc `radius = 8px`, chiều cao `32px`, padding ngang `10px`, nền `#1E2128`, viền `1px` `#32363F`:
1. **Ô Region:** Icon góc chữ L nhỏ (`13×13`, màu `#9CA3AF`) + chuỗi phím tắt (mặc định `PrintScreen`).
2. **Ô Fullscreen:** Icon màn hình nhỏ (`13×13`, màu `#9CA3AF`) + chuỗi phím tắt (mặc định `Ctrl+PrintScreen`).
3. **Ô Active Window:** Icon cửa sổ nhỏ (`13×13`, màu `#9CA3AF`) + chuỗi phím tắt (mặc định `Alt+PrintScreen`).

* **Cơ chế ghi nhận phím tắt mới (Hotkey Recording):**
  * Khi click vào một ô: ô chuyển sang trạng thái **Listening** — viền đổi sang cam `#EA580C`, nền `0x1FEA580C`, chữ hiển thị `Press key...`.
  * Nhấn tổ hợp phím bất kỳ (`Ctrl`/`Alt`/`Shift` + phím chính) để gán ngay lập tức và thoát trạng thái Listening.
  * Nhấn `Esc` để hủy ghi nhận và giữ lại phím cũ.

*(Vạch ngăn cách `Divider 3`: rộng `1px`, cao `22px`, màu `#2D313A`)*

### Nhóm 5: Nút hành động (Action Buttons)
Khoảng cách giữa 2 nút: `8px`:
1. **Nút `Cancel`:** Kích thước `66×32 px`, bo góc `8px`, nền `#23262F`, viền `1px` `#32363F`, chữ `#E5E7EB` (Hover: nền `#2E323D`, chữ `#FFFFFF`). Bấm hoặc nhấn `Esc` (khi không ghi phím) để đóng mà không lưu.
2. **Nút `Save` (CTA):** Kích thước `62×32 px`, bo góc `8px`, nền cam đặc `#EA580C`, chữ trắng `#FFFFFF` in đậm nhẹ (Hover: nền `#C2410C`). Bấm hoặc nhấn `Enter` để lưu cấu hình vào `rustshot.ini`, cập nhật phím tắt hệ thống và đóng thanh.

---

## 3. YÊU CẦU KỸ THUẬT TRIỂN KHAI (CHO ANTIGRAVITY)

1. **Tái sử dụng 100% hạ tầng render của `shot-core`:**
   * Tái sử dụng `draw_capsule_aa`, `draw_rounded_rect_stroke_aa`, `fill_rounded_rect` từ `shot-core/src/raster.rs` để vẽ toàn bộ khung thanh, nút bấm và các icon `16×16` / `13×13`.
   * Vẽ chữ (`EN`, `VI`, `PrintScreen`, `Ctrl+PrintScreen`, `Cancel`, `Save`) bằng API font hệ thống gọn nhẹ sẵn có trong `shot-platform` (GDI/DirectWrite trên Windows, FreeType `dlopen` trên Linux).
2. **HiDPI & Dirty-Rect:**
   * Toàn bộ kích thước và tọa độ nhân theo `dpi_scale` của màn hình đang mở cửa sổ.
   * Chỉ vẽ lại (`WM_PAINT` / `wl_surface.commit`) khi người dùng hover, click hoặc nhấn phím.
3. **Đồng bộ cấu hình:**
   * Đọc/ghi trực tiếp qua bộ parser `shot-core/src/ini.rs` (các khóa: `default_mode`, `language`, `hotkey_region`, `hotkey_fullscreen`, `hotkey_window`).

---

## 4. CỔNG KIỂM DUYỆT (VERIFICATION CHECKLIST)

- [x] `cargo check --workspace` và `cargo test --workspace` pass 100% (`42/42` tests, kể cả Linux cross-check `x86_64-unknown-linux-gnu`).
- [x] Không thêm bất kỳ dependency nào vào `Cargo.toml`.
- [x] Thanh cài đặt hiển thị gọn 1 hàng duy nhất (`794×52` logical px, HiDPI scale), không viền cửa sổ OS, không có chữ `RustShot Settings`.
- [x] Kéo di chuyển được thanh bằng chuột (`WM_NCHITTEST -> HTCAPTION` / X11 `XMoveWindow`), chọn được 3 chế độ bằng icon, đổi được ngôn ngữ, ghi nhận được phím tắt mới và lưu xuống `rustshot.ini`.
- [x] CPU ở mức `0.0%` khi mở thanh cài đặt và không thao tác chuột/phím (`GetMessageW` / `poll()` 100% Event-Driven).
- [x] Build `release-min` và báo cáo dung lượng thực tế: `146,432 bytes` (`143.00 KB`, tăng **`+4.00 KB`**, đạt cổng `< 6 KB` so với `139.00 KB`).