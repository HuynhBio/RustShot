# RUSTSHOT — ĐẶC TẢ BỘ ICON THANH CÔNG CỤ (PHONG CÁCH 1 — ANTIGRAVITY SPEC)

> **Mục tiêu:** Thiết kế lại toàn bộ biểu tượng trên thanh công cụ theo **Phong cách 1 (Linear / Lucide-style)**: nét mảnh đồng nhất, đầu nét bo tròn (`round cap`), chống răng cưa mượt mà (sub-pixel AA) và hình dáng đặc trưng giúp phân biệt từng công cụ ngay lập tức.
>
> **Ràng buộc Zero-Bloat:** Vẽ 100% bằng toán học SDF trong `shot-core` (`#![no_std]`), **không thêm crate**, **không nhúng ảnh PNG/SVG**, dung lượng mã nguồn tăng thêm **< 6 KB**.

---

## 1. NGUYÊN LÝ RENDER CHỐNG RĂNG CƯA (ANALYTICAL SDF PRIMITIVES)

Lý do icon cũ bị răng cưa và khó nhìn là do vẽ nét 1px cứng (Bresenham không AA). Để đạt độ sắc nét chuẩn Lucide/SVG trên cả màn hình thường và HiDPI, triển khai 4 hàm primitive chống răng cưa trong `shot-core/src/raster.rs` (tổng cộng ~80 dòng code):

1. **`draw_capsule_aa(buf, x0, y0, x1, y1, half_w, color)`** *(Quan trọng nhất)*:
   * Tính khoảng cách Euclid từ tâm pixel `(px + 0.5, py + 0.5)` đến đoạn thẳng `(x0, y0)-(x1, y1)`.
   * Độ phủ alpha: `cov = clamp(half_w + 0.5 - dist, 0.0, 1.0)`.
   * Tự động tạo **đầu nét bo tròn (round cap)** và đường chéo mịn mượt ở mọi góc độ.
2. **`draw_circle_ring_aa(buf, cx, cy, r, half_w, color)`**:
   * `dist = abs(hypot(px - cx, py - cy) - r)`, `cov = clamp(half_w + 0.5 - dist, 0.0, 1.0)`.
3. **`draw_arc_aa(buf, cx, cy, r, start_deg, end_deg, half_w, color)`**:
   * Dùng để vẽ mũi tên cong cho **Undo / Redo** mượt mà.
4. **`draw_rounded_rect_stroke_aa(buf, rect, radius, half_w, color)`**:
   * Dùng cho khung chữ nhật, biểu tượng Copy và đĩa mềm Save.

### Quy chuẩn hệ tọa độ Icon
* Mọi icon được định nghĩa trên hệ tọa độ chuẩn hóa **`16.0 × 16.0`** (vùng vẽ an toàn `1.5 .. 14.5`, căn giữa trong nút `30 × 30 px`).
* Độ dày nét chuẩn: `stroke_width = 1.5px` (`half_w = 0.75`).
* Tự động nhân tọa độ và `half_w` theo hệ số `dpi_scale` (ví dụ `1.0`, `1.25`, `1.5`, `2.0`).

---

## 2. ĐẶC TẢ HÌNH DÁNG CHI TIẾT TỪNG BIỂU TƯỢNG (16×16 GRID)

Bảng dưới đây định nghĩa hình dáng chuẩn giúp khắc phục triệt để lỗi khó phân biệt ở bản cũ:

| STT | Công cụ | Thiết kế chuẩn (Phong cách 1) | Điểm khác biệt so với bản cũ |
| :---: | :--- | :--- | :--- |
| 1 | **Pencil** | Thân bút chì nghiêng 45° hướng xuống trái: khung chữ nhật nghiêng từ `(11.5, 2.5)` đến `(4.5, 9.5)`, đầu nhọn tam giác tại `(2.5, 13.5)`, thêm 1 vạch ngang nhỏ ngăn phần tẩy/ngòi bút. | Không còn là 1 gạch chéo `/` đơn điệu. |
| 2 | **Line** | Đoạn thẳng chéo từ `(3.5, 12.5)` đến `(12.5, 3.5)` kèm **2 vòng tròn nhỏ rỗng** (`r = 1.8`) ở hai đầu mút (cắt nét thẳng dừng ở viền vòng tròn). | Phân biệt hoàn toàn với Pencil và Arrow. |
| 3 | **Arrow** | Thân thẳng chéo `(3.5, 12.5) → (12.5, 3.5)` + đầu mũi tên chữ V mở (`(7.0, 3.5) → (12.5, 3.5) → (12.5, 9.0)`). | Đầu nét bo tròn, sắc nét. |
| 4 | **Marker** | Thân bút dạ quang nghiêng 45° dày hơn bút chì, đầu vát chéo ở `(3.0, 11.5)` + **1 gạch ngang mảnh phía dưới** `(2.5, 13.5) → (10.5, 13.5)` thể hiện nét tô. | Thay thế thanh ngang đặc cũ rất khó hiểu. |
| 5 | **RectOutline** | Hình chữ nhật bo góc nhẹ: `(2.0, 3.5, 12.0, 9.0)`, `radius = 1.8`. | Mềm mại, cân đối hơn. |
| 6 | **Circle** | Đường tròn mượt `center = (8.0, 8.0)`, `r = 5.5`. | Không còn răng cưa 4 góc. |
| 7 | **Counter** | Đường tròn viền mảnh `r = 5.8` (rỗng bên trong) + chữ số `1` nét mảnh căn giữa. | Thanh thoát hơn nền trắng đặc cũ. |
| 8 | **Pixelate** | Lưới bàn cờ `3 × 3` ô vuông (`3.5 × 3.5 px` mỗi ô, khe `0.5 px`): các ô chéo chính màu trắng `100%`, các ô xen kẽ màu trắng mờ `35%` (`0x59FFFFFF`). | Tạo cảm giác hiệu ứng làm mờ/mosaic rõ ràng. |
| 9 | **Text** | Chữ `T` chuẩn với thanh ngang trên `(3.5, 3.0) → (12.5, 3.0)` có 2 chân serif nhỏ rủ xuống `1.5px`, trục dọc `(8.0, 3.0) → (8.0, 13.0)` có chân đế ngang `(6.0, 13.0) → (10.0, 13.0)`. | Sắc nét, dễ nhận diện. |
| 10 | **ColorSwatch** | Hình tròn đặc màu nét hiện tại (`r = 5.5`) + viền ngoài màu trắng `1.5px` (`r = 6.2`). | Mịn viền, không bị vỡ hạt. |
| 11 | **Undo** | Mũi tên cong chữ U ngược chiều kim đồng hồ: nửa vòng tròn bên phải (`r = 3.2`) nối thanh ngang trên có đầu mũi tên chỉ sang trái. | Thay mũi tên thẳng `←` cũ. |
| 12 | **Redo** | Đối xứng gương của **Undo** (cong sang phải). Khi stack rỗng giảm opacity xuống `35%`. | Thay mũi tên thẳng `→` cũ. |
| 13 | **Pin** | Đinh ghim nghiêng 45°: đầu ghim ngang `(8.5, 2.5) → (13.5, 7.5)`, thân thắt eo, đế ghim `(5.5, 5.5) → (10.5, 10.5)` và mũi kim nhọn xuống `(2.5, 13.5)`. | Rõ hình chiếc ghim, bỏ hình phễu cũ. |
| 14 | **Copy** | 2 hình chữ nhật bo góc chồng lên nhau: tờ trước `(2.5, 5.0, 8.0, 9.0)`, tờ sau ló ra góc trên phải `(5.5, 2.0, 8.0, 9.0)` (chỉ vẽ phần không bị tờ trước che). | Gọn gàng, chuẩn hệ điều hành hiện đại. |
| 15 | **Save As** *(Nếu có)* | Icon đĩa mềm viền mảnh + dấu `+` nhỏ màu cam `#EA580C` ở góc dưới phải. | Giữ đồng bộ nét `1.5px`. |
| 16 | **Save (CTA)** | Nút bo góc `radius = 6px`, nền `#EA580C`, chứa icon đĩa mềm trắng (`14×14`) + chữ **`Save`** (Title Case, không dùng `SAVE` răng cưa). | Dễ đọc, chuyên nghiệp. |
| 17 | **Close** | Hai đoạn thẳng chéo `(4.0, 4.0) → (12.0, 12.0)` và `(12.0, 4.0) → (4.0, 12.0)`. | Mượt, cân đối. |

---

## 3. TRẠNG THÁI MÀU SẮC & TƯƠNG TÁC (INTERACTION STATES)

| Trạng thái nút | Nền nút (`30×30 px`, `rx = 6px`) | Màu nét Icon |
| :--- | :--- | :--- |
| **Mặc định (Idle)** | Trong suốt (`0x00000000`) | `#E5E7EB` (`0xFFE5E7EB`) |
| **Di chuột (Hover)** | `#282C34` (`0xFF282C34`) | `#FFFFFF` (`0xFFFFFFFF`) |
| **Đang chọn (Active Tool)** | `#EA580C` 20% (`0x33EA580C`) | `#EA580C` (`0xFFEA580C`) |
| **Vô hiệu (Disabled Undo/Redo)** | Trong suốt | `#E5E7EB` 35% (`0x59E5E7EB`) |
| **Nút `Save` (Mặc định / Hover)** | `#EA580C` / `#C2410C` | `#FFFFFF` |
| **Nút `Close` (Hover)** | `#EF4444` 20% (`0x33EF4444`) | `#F87171` |

---

## 4. XỬ LÝ CHỮ `Save` KHÔNG RĂNG CƯA (ZERO-BLOAT)

Thay vì dùng font bitmap 5×7 răng cưa cho chữ `SAVE`:
* Vẽ chữ **`Save`** (chiều cao ~11px) bằng chính các hàm `draw_capsule_aa` và `draw_arc_aa` (hoặc lưu mảng alpha 4-bit anti-aliased dựng sẵn cho đúng 4 ký tự `S`, `a`, `v`, `e` — chỉ tốn **~180 byte** trong binary).
* Kết quả: chữ `Save` mịn như font hệ thống nhưng **0% phụ thuộc DirectWrite/FreeType**.

---

## 5. CỔNG KIỂM DUYỆT (VERIFICATION CHECKLIST)

* [ ] `cargo check --workspace` và `cargo test --workspace` pass 100%.
* [ ] Không thêm bất kỳ dependency nào vào `Cargo.toml`.
* [ ] Tất cả 17 biểu tượng hiển thị sắc nét, không răng cưa ở đường chéo và đường tròn.
* [ ] Phân biệt rõ ràng ngay lập tức giữa `Pencil`, `Line`, `Arrow`, `Marker`, `Undo/Redo`, `Pin`.
* [ ] Chữ `Save` trên nút cam mịn, không bị vỡ hạt.
* [ ] Build `release-min` và xác nhận dung lượng binary tăng **< 6 KB** so với bản trước.