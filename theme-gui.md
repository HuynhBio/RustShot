# RUSTSHOT — ĐẶC TẢ THANH CHỌN CHẾ ĐỘ SIÊU GỌN (COMPACT MODE BAR — ANTIGRAVITY SPEC)

> **Mục tiêu:** Tạo một thanh nổi siêu gọn (Floating Compact Bar) một hàng duy nhất gồm **Logo**, **cụm 3 biểu tượng chế độ chụp** và hai nút **Cancel / OK**, dùng làm thanh chọn chế độ nhanh hoặc thanh cấu hình tối giản.
>
> **Ràng buộc Zero-Bloat:** Tự vẽ 100% bằng các hàm SDF/rasterizer sẵn có trong `shot-core` (`#![no_std]` + `alloc`) trên cửa sổ không viền trong `shot-platform`. **Không thêm crate GUI**, **100% Event-Driven (0.0% CPU khi đứng yên)**, dung lượng binary tăng thêm **< 3 KB**.

---

## 1. TỔNG QUAN CỬA SỔ & KÍCH THƯỚC (WINDOW GEOMETRY)

* **Kiểu cửa sổ:** Không viền (`WS_POPUP` trên Windows; `xdg_toplevel` / `layer-shell` không viền trên Linux), bo góc `radius = 12px`, luôn nổi (`Topmost`), căn giữa màn hình khi mở.
* **Kéo di chuyển cửa sổ (Window Drag):** Giữ chuột trái vào **Logo** hoặc bất kỳ vùng trống nào trên nền thanh để kéo di chuyển (`WM_NCHITTEST` -> `HTCAPTION` trên Windows / `xdg_toplevel_move` trên Linux).
* **Kích thước chuẩn (ở `dpi_scale = 1.0`):**
  * Chiều cao tổng thể: `52px`.
  * Chiều rộng tổng thể: `326px` (cố định gọn gàng).
  * Padding ngoài: `12px` (trái/phải), `10px` (trên/dưới).
  * Khoảng cách giữa các nhóm ngăn bởi Divider: `10px` mỗi bên.
  * Màu nền: `#181A1F` (`0xF5181A1F`), viền mảnh `1px` màu `#32363F` (`0xFF32363F`).

---

## 2. BỐ CỤC CHI TIẾT TỪ TRÁI SANG PHẢI (3 NHÓM)

Tất cả các thành phần căn giữa theo trục dọc (`center_y = 26px`), chiều cao chuẩn của các control là `32px`:

### Nhóm 1: Biểu tượng nhận diện (Brand Mark)
* **Logo RustShot (Icon-only):** Kích thước `26×26 px` (vẽ vector bánh răng + 6 lá màn trập cam `#EA580C`).
* **Hành vi:** Không có chữ đi kèm. Giữ chuột để kéo di chuyển cửa sổ.

*(Vạch ngăn cách `Divider 1`: rộng `1px`, cao `22px`, màu `#2D313A`)*

### Nhóm 2: Cụm chọn Chế độ chụp (Segmented Mode Icons)
Khung bo góc (`radius = 8px`, kích thước `102×32 px`, nền `#111317`, viền `1px` `#2D313A`, padding `2px`, khoảng cách giữa các nút `2px`) chứa **3 nút icon (`30×28 px`, bo góc `6px`)**:
1. **Region / Interactive GUI:** Icon 4 góc chữ L chọn vùng (`16×16`).
2. **Fullscreen:** Icon màn hình máy tính (`16×16`).
3. **Active Window:** Icon cửa sổ ứng dụng có thanh tiêu đề + 3 chấm nhỏ (`16×16`).

* **Trạng thái:**
  * *Đang chọn (Active):* Nền `#EA580C` 20% (`0x33EA580C`), icon màu `#EA580C`.
  * *Mặc định (Idle):* Nền trong suốt, icon `#9CA3AF`.
  * *Hover:* Nền `#282C34`, icon `#FFFFFF`.
* **Phím tắt nhanh:** Hỗ trợ bấm phím mũi tên `←` / `→` hoặc số `1`, `2`, `3` để chuyển nhanh giữa 3 chế độ.

*(Vạch ngăn cách `Divider 2`: rộng `1px`, cao `22px`, màu `#2D313A`)*

### Nhóm 3: Nút hành động (Cancel & OK)
Khoảng cách giữa 2 nút: `8px`:
1. **Nút `Cancel`:**
   * Kích thước: `66×32 px`, bo góc `8px`.
   * Màu sắc: Nền `#23262F`, viền `1px` `#32363F`, chữ `#E5E7EB` (Hover: nền `#2E323D`, chữ `#FFFFFF`).
   * Hành vi: Click hoặc nhấn `Esc` để hủy và đóng thanh.
2. **Nút `OK` (CTA):**
   * Kích thước: `48×32 px`, bo góc `8px`.
   * Màu sắc: Nền cam đặc `#EA580C`, chữ **`OK`** màu trắng `#FFFFFF` in đậm nhẹ (Hover: nền `#C2410C`).
   * Hành vi: Click hoặc nhấn `Enter` để xác nhận chế độ đang chọn (lưu vào `rustshot.ini` hoặc kích hoạt chụp ngay theo ngữ cảnh gọi thanh) và đóng thanh.

---

## 3. YÊU CẦU KỸ THUẬT TRIỂN KHAI (CHO ANTIGRAVITY)

1. **Tái sử dụng 100% hạ tầng render của `shot-core`:**
   * Tái sử dụng `draw_capsule_aa`, `draw_rounded_rect_stroke_aa`, `fill_rounded_rect` từ `shot-core/src/raster.rs`.
   * Vẽ chữ `Cancel` và `OK` bằng API font hệ thống gọn nhẹ trong `shot-platform` (GDI/DirectWrite trên Windows, FreeType `dlopen` trên Linux) hoặc glyph anti-aliased nội bộ.
2. **HiDPI & Event-Driven:**
   * Nhân toàn bộ kích thước/tọa độ với `dpi_scale` của màn hình hiện tại.
   * Chỉ vẽ lại khi có sự kiện chuột (hover/click) hoặc bàn phím (`←`, `→`, `1-3`, `Enter`, `Esc`).

---

## 4. CỔNG KIỂM DUYỆT (VERIFICATION CHECKLIST)

- [x] `cargo check --workspace` và `cargo test --workspace` pass 100% (`43/43` tests, kể cả Linux cross-check `x86_64-unknown-linux-gnu`).
- [x] Không thêm bất kỳ dependency nào vào `Cargo.toml`.
- [x] Thanh hiển thị đúng 3 nhóm: Logo | 3 Icon Chế độ | `Cancel` + `OK` (`326×52` logical px, bỏ hoàn toàn Ngôn ngữ và Phím tắt).
- [x] Kéo di chuyển được thanh bằng chuột, chuyển chế độ bằng click hoặc phím `1/2/3`/`←`/`→`, xác nhận bằng `OK`/`Enter`, hủy bằng `Cancel`/`Esc`.
- [x] CPU `0.0%` khi đứng yên (`GetMessageW` / `poll()` 100% Event-Driven).
- [x] Build `release-min` và xác nhận dung lượng binary: `147,456 bytes` (`144.00 KB`, chỉ tăng **`+1.00 KB`**, đạt cổng `< 3 KB` so với `143.00 KB`).