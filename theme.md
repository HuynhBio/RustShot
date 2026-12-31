# RUSTSHOT — ĐẶC TẢ GIAO DIỆN OVERLAY (PHƯƠNG ÁN 2 — ANTIGRAVITY SPEC)

> **Mục tiêu:** Nâng cấp giao diện khung chọn vùng và thanh công cụ nổi theo **Phương án 2** (Khung ngắm góc chữ L màu cam + Nhãn kích thước + Thanh công cụ hợp nhất 1 hàng tối giản).
>
> **Ràng buộc bắt buộc:** Toàn bộ giao diện phải được vẽ thuần bằng toán học/pixel trong `shot-core` (`#![no_std]` + `alloc`), **không thêm crate GUI**, **không nhúng ảnh PNG icon**, giữ nguyên kiến trúc **Single-Buffer + Dirty-Rect** và **0.0% CPU khi đứng yên**.

---

## 1. BẢNG MÀU CHUẨN (COLOR PALETTE — ARGB8888)

Tất cả màu sắc được định nghĩa dưới dạng hằng số `u32` (`0xAARRGGBB`) trong `shot-core/src/theme.rs` (hoặc `toolbar.rs`):

| Thành phần | Mã HEX | Giá trị `u32` | Mô tả |
| :--- | :--- | :--- | :--- |
| **Cam Rust chủ đạo (Accent)** | `#EA580C` | `0xFFEA580C` | Góc chữ L, nút `Save`, chấm màu đang chọn |
| **Cam đậm (Hover/Active)** | `#C2410C` | `0xFFC2410C` | Nền nút `Save` khi hover hoặc nhấn |
| **Nền Active Tool (Tinted)** | `#EA580C` (20%) | `0x33EA580C` | Nền mờ cam cho công cụ đang được chọn |
| **Viền khung chọn (Hairline)** | `#D1D5DB` | `0xCCD1D5DB` | Viền mảnh 1px bao quanh vùng chụp |
| **Điểm neo cạnh (Edge Handle)** | `#FFFFFF` | `0xFFFFFFFF` | Chấm tròn nhỏ nằm giữa 4 cạnh |
| **Nền Toolbar & Badge** | `#181A1F` (94%) | `0xF0181A1F` | Nền tối mờ nhẹ, nổi bật trên mọi hình nền |
| **Viền Toolbar & Badge** | `#32363F` | `0xFF32363F` | Viền mảnh 1px tạo độ sắc nét |
| **Vạch ngăn cách (Divider)** | `#2D313A` | `0xFF2D313A` | Vạch dọc 1px chia nhóm công cụ |
| **Icon mặc định** | `#E5E7EB` | `0xFFE5E7EB` | Nét vẽ icon sắc nét |
| **Icon khi Hover** | `#FFFFFF` | `0xFFFFFFFF` | Sáng hơn + nền `#282C34` (`0xFF282C34`) |
| **Chữ trên Badge & Nút Save** | `#FFFFFF` | `0xFFFFFFFF` | Tương phản cao |
| **Lớp làm tối nền ngoài** | `#000000` (50%) | `0x80000000` | Tính on-the-fly bằng dịch bit `pixel >> 1` |

---

## 2. ĐẶC TẢ CHI TIẾT 3 THÀNH PHẦN GIAO DIỆN

### 2.1. Khung Chọn Vùng (Selection Frame)
Thay thế khung xanh dương cũ bằng phong cách khung ngắm hiện đại:
* **Viền chính:** Đường viền liền mảnh `1px`, màu `#CCD1D5DB` chạy sát bên ngoài vùng chọn (`Rect`).
* **4 Góc chữ L (Corner Brackets):**
  * Vẽ ở 4 góc (`Top-Left`, `Top-Right`, `Bottom-Left`, `Bottom-Right`), ôm sát góc ngoài của `Rect`.
  * Kích thước: Chiều dài mỗi cạnh chữ L = `14px`, độ dày = `3px`, màu **Cam Rust** (`0xFFEA580C`).
  * Vùng nhận chuột (Hitbox) cho mỗi góc: `16×16 px` để dễ kéo thả.
* **4 Điểm neo giữa cạnh (Edge Handles):**
  * Hình tròn đặc đường kính `6px` (`radius = 3px`), màu trắng (`0xFFFFFFFF`), viền ngoài `1px` tối (`0x99000000`) để luôn thấy rõ kể cả trên nền trắng.
  * Vị trí: Chính giữa 4 cạnh (Top, Bottom, Left, Right). Hitbox: `12×12 px`.

### 2.2. Nhãn Kích Thước (Dimension Pill Badge)
Hiển thị kích thước vùng chọn theo thời gian thực (ví dụ: `1164 × 658`):
* **Vị trí mặc định:** Góc trên bên trái, ngay phía trên khung chọn (`x = rect.x`, `y = rect.y - badge_h - 8`).
* **Tự động lật (Auto-Flip):** Nếu `rect.y < badge_h + 12` (sát mép trên màn hình), tự động đẩy vào góc trên bên trong vùng chọn (`x = rect.x + 8`, `y = rect.y + 8`).
* **Hình dáng:** Hình chữ nhật bo góc `radius = 6px`, chiều cao `24px`, padding ngang `8px`, nền `0xF0181A1F`, viền `1px` `0xFF32363F`.
* **Chữ số (Zero-Bloat Font):** Dùng mảng bitmap font nội bộ siêu nhẹ (5×7 hoặc 6×9 pixel, chỉ chứa các ký tự `0-9`, `×`, ` `, `S`, `a`, `v`, `e` — tốn **< 300 byte** trong binary) để không phải gọi FreeType/DirectWrite khi kéo chuột.

### 2.3. Thanh Công Cụ Nổi Hợp Nhất (Unified Single-Row Toolbar)
Gộp 2 hàng cũ thành **1 hàng ngang duy nhất** gọn gàng, căn giữa theo chiều ngang của vùng chọn:
* **Kích thước tổng thể:**
  * Chiều cao: `40px`, bo góc `radius = 10px`.
  * Padding ngoài: `6px`, khoảng cách giữa các nút: `4px`.
  * Nền: `0xF0181A1F`, viền `1px` `0xFF32363F`, bóng đổ mềm giả lập `2px` (`0x40000000` ở cạnh dưới) để tách khỏi nền tối.
* **Vị trí & Tự động tránh tràn màn hình:**
  * Mặc định: Căn giữa bên dưới khung chọn (`y = rect.bottom() + 12`).
  * Nếu chạm mép dưới màn hình: Đẩy lên trên khung chọn (`y = rect.y - toolbar_h - 12`).
  * Nếu khung chọn phủ kín toàn màn hình: Đặt nổi bên trong sát cạnh dưới (`y = screen_h - toolbar_h - 16`).
  * Luôn kẹp tọa độ ngang `x` trong khoảng `[8, screen_w - toolbar_w - 8]`.

#### Thứ tự các nút từ trái sang phải (3 Nhóm ngăn bởi Divider `1×20 px`):

**Nhóm 1 — Công cụ vẽ & chú thích (Nút vuông `30×30 px`, bo góc `6px`):**
1. `Pencil` (Bút chì tự do)
2. `Line` (Đường thẳng)
3. `Arrow` (Mũi tên — khi active: nền `0x33EA580C`, icon màu `#EA580C`)
4. `Marker` (Bút dạ quang)
5. `RectOutline` (Khung chữ nhật)
6. `Circle` (Hình tròn / Elip)
7. `Counter` (Vòng tròn đánh số `1`)
8. `Pixelate` (Ô bàn cờ làm mờ/vỡ hạt)
9. `Text` (Chữ `T`)
10. `ColorSwatch` (Chấm tròn đường kính `16px` hiển thị màu nét hiện tại, viền trắng `1px`; bấm để mở Color Wheel)

*(Vạch ngăn cách `Divider 1`)*

**Nhóm 2 — Lịch sử thao tác (Nút vuông `28×28 px`):**
11. `Undo` (Mũi tên quay lại — mờ `40%` nếu stack rỗng)
12. `Redo` (Mũi tên tiến tới — mờ `40%` nếu stack rỗng)

*(Vạch ngăn cách `Divider 2`)*

**Nhóm 3 — Thao tác xuất & đóng:**
13. `Pin` (Icon đinh ghim — nút vuông `28×28 px`)
14. `Copy` (Icon hai tờ giấy — nút vuông `28×28 px`)
15. `Save` (**Nút CTA nổi bật:** hình chữ nhật bo góc `6px`, kích thước `68×28 px`, nền cam đặc `0xFFEA580C`, chứa icon đĩa mềm `14×14` + chữ `Save` màu trắng)
16. `Close` (Icon dấu `×` — nút vuông `28×28 px`, hover chuyển nền đỏ nhẹ `0x33EF4444` và icon `#F87171`)

---

## 3. HƯỚNG DẪN KỸ THUẬT TRIỂN KHAI (CHO ANTIGRAVITY)

1. **Vẽ hình bo góc & chống răng cưa trong `shot-core/src/raster.rs`:**
   * Viết hàm `fill_rounded_rect(buf, rect, radius, color)` và `stroke_rounded_rect(...)` dùng khoảng cách SDF đơn giản bằng số nguyên/fixed-point để bo góc mượt mà cho Toolbar, Badge và nút `Save`.
   * Vẽ toàn bộ icon `16×16` bằng các primitive có sẵn (`draw_line_aa`, `draw_circle_aa`, `draw_rect`) với nét `1.5px` đồng nhất.
2. **Tối ưu Dirty-Rect (`shot-core/src/dirty.rs`):**
   * Khi hover qua các nút trên Toolbar: **Chỉ đánh dấu Dirty-Rect đúng bằng khung Toolbar** (không vẽ lại vùng chọn hay nền).
   * Khi kéo vùng chọn: Gộp `old_rect` (mở rộng thêm viền chữ L + Badge + Toolbar cũ) với `new_rect` (kèm Badge + Toolbar mới) để cập nhật sạch sẽ không để lại bóng ma (ghosting).
3. **Không tăng dung lượng binary:**
   * Đảm bảo toàn bộ phần nâng cấp UI này tăng **< 8 KB** vào file `release-min`.

---

## 4. CỔNG KIỂM DUYỆT (VERIFICATION CHECKLIST)

Sau khi triển khai, Agent phải kiểm tra và báo cáo đủ các mục sau:
- [ ] `cargo check --workspace` và `cargo test --workspace` pass 100%.
- [ ] Không thêm bất kỳ dependency nào vào `Cargo.toml`.
- [ ] Khung chọn có viền mảnh + 4 góc chữ L màu cam + 4 chấm tròn cạnh + nhãn kích thước góc trên trái.
- [ ] Thanh công cụ gộp đúng 1 hàng duy nhất, có nút `Save` màu cam nổi bật, tự động lật vị trí khi kéo khung sát mép màn hình.
- [ ] Build `release-min` và báo cáo dung lượng thực tế (hiện tại `shot-app.exe` đang là ~94 KB, sau khi nâng cấp UI phải giữ **< 120 KB**).