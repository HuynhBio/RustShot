# RUSTSHOT — ĐẶC TẢ THIẾT KẾ LOGO & ICON (ICON-ONLY)

> **Phiên bản chọn:** Phương án 1 — **Bánh răng Rust & Màn trập máy ảnh** (Loại bỏ hoàn toàn phần chữ `rustshot`).  
> **Mục đích:** Dùng làm App Icon (Windows `.ico`, Linux `.svg`/`.png`), biểu tượng khay hệ thống (System Tray), Favicon và ảnh đại diện dự án GitHub.

---

## 1. TỔNG QUAN Ý TƯỞNG & BỐ CỤC

Biểu tượng được thiết kế theo phong cách **Flat Vector tối giản**, cân đối hình học 100%, không chứa văn bản để đảm bảo độ sắc nét ở mọi kích thước (từ `16×16 px` trên thanh tác vụ đến `512×512 px` trên màn hình 4K).

### Cấu trúc hình học (từ ngoài vào trong)
1. **Vòng bánh răng ngoài (Rust Gear):**
   * Hình tròn cơ khí màu xám than đậm với các răng cưa đều nhau (đại diện cho ngôn ngữ **Rust** và hiệu năng hệ thống).
   * Tỷ lệ đường kính ngoài chiếm ~92% khung vuông (`viewBox="0 0 512 512"`), chừa lề an toàn 4% mỗi cạnh.
2. **Vòng đệm phân tách (Gap Ring):**
   * Khoảng trống trong suốt (hoặc trắng khi đặt trên nền tối) tách biệt rõ ràng giữa bánh răng cơ khí và cụm màn trập bên trong.
3. **Cụm màn trập 6 lá (Camera Shutter Aperture):**
   * Gồm **6 lá khẩu độ** màu cam gỉ sét sắp xếp đối xứng xoay 60°, tạo thành **lỗ lục giác rỗng ở chính giữa**.
   * Các đường khe hở giữa 6 lá có độ dày đồng nhất, đủ lớn để không bị dính nét khi thu nhỏ xuống `16×16 px`.

---

## 2. BẢNG MÀU CHUẨN (COLOR PALETTE)

| Thành phần | Tên màu | Mã HEX | Mã RGB | Ghi chú sử dụng |
| :--- | :--- | :--- | :--- | :--- |
| **Lá màn trập (Chủ đạo)** | Rust Orange | `#D84E00` | `rgb(216, 78, 0)` | Tạo điểm nhấn thị giác mạnh, mang chất Rust |
| **Bánh răng & Viền khe** | Charcoal Dark | `#1E1E1E` | `rgb(30, 30, 30)` | Tương phản cao trên nền sáng |
| **Bánh răng (Bản Dark Mode)** | Light Silver | `#E5E7EB` | `rgb(229, 231, 235)` | Dùng thay cho `#1E1E1E` nếu hiển thị trên nền đen tuyền |
| **Nền & Lỗ giữa** | Transparent | `none` | `rgba(0,0,0,0)` | Luôn xuất nền trong suốt (Alpha = 0) |

---

## 3. QUY CHUẨN KÍCH THƯỚC & ĐỊNH DẠNG XUẤT FILE

### 3.1. Windows (`.ico`)
Đóng gói 1 tệp `assets/rustshot.ico` duy nhất chứa các kích thước chuẩn:
* `16×16 px` (Taskbar nhỏ, tiêu đề cửa sổ, System Tray)
* `32×32 px` (Taskbar chuẩn, Alt+Tab)
* `48×48 px` (Desktop icon)
* `256×256 px` (Nén PNG bên trong `.ico` để giữ dung lượng tệp `.ico` < 15 KB, không làm phình binary)

### 3.2. Linux (`.svg` & `.png`)
* **Vector chuẩn:** `assets/rustshot.svg` (cài đặt vào `/usr/share/icons/hicolor/scalable/apps/rustshot.svg`).
* **Bitmap dự phòng:** `16×16`, `32×32`, `48×48`, `128×128`, `256×256 px` (nén tối đa bằng `oxipng -o 6`).
* **Symbolic Tray Icon (Tùy chọn):** Phiên bản đơn sắc (`#FFFFFF` hoặc `#1E1E1E`, giữ nguyên hình dáng bánh răng + 6 lá khẩu độ) cho các thanh trạng thái Wayland (Waybar, Polybar).

---

## 4. MÃ NGUỒN SVG CHUẨN (MINIMAL VECTOR)

Có thể lưu trực tiếp đoạn mã dưới đây thành `assets/rustshot.svg` để dựng icon tự động bằng `resvg` / `inkscape` / `imagemagick`:

```xml
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">
  <defs>
    <!-- Cắt vùng màn trập tròn bên trong -->
    <clipPath id="aperture-clip">
      <circle cx="256" cy="256" r="142"/>
    </clipPath>
  </defs>

  <!-- 1. Vòng bánh răng ngoài (Charcoal Dark) -->
  <g fill="#1E1E1E">
    <!-- 24 răng cưa xoay đều 15 độ -->
    <g id="gear-teeth">
      <rect x="242" y="24" width="28" height="44" rx="4"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(15 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(30 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(45 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(60 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(75 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(90 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(105 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(120 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(135 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(150 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(165 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(180 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(195 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(210 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(225 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(240 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(255 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(270 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(285 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(300 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(315 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(330 256 256)"/>
      <rect x="242" y="24" width="28" height="44" rx="4" transform="rotate(345 256 256)"/>
    </g>
    <!-- Thân bánh răng rỗng giữa -->
    <path fill-rule="evenodd" d="M256,56 A200,200 0 1,0 256,456 A200,200 0 1,0 256,56 Z M256,98 A158,158 0 1,1 256,414 A158,158 0 1,1 256,98 Z"/>
  </g>

  <!-- 2. Vòng viền trong bao quanh màn trập -->
  <circle cx="256" cy="256" r="148" fill="none" stroke="#1E1E1E" stroke-width="12"/>

  <!-- 3. Cụm 6 lá màn trập (Rust Orange) -->
  <g clip-path="url(#aperture-clip)" fill="#D84E00" stroke="#1E1E1E" stroke-width="10" stroke-linejoin="miter">
    <polygon points="256,190 314,190 390,60 180,60"/>
    <polygon points="256,190 314,190 390,60 180,60" transform="rotate(60 256 256)"/>
    <polygon points="256,190 314,190 390,60 180,60" transform="rotate(120 256 256)"/>
    <polygon points="256,190 314,190 390,60 180,60" transform="rotate(180 256 256)"/>
    <polygon points="256,190 314,190 390,60 180,60" transform="rotate(240 256 256)"/>
    <polygon points="256,190 314,190 390,60 180,60" transform="rotate(300 256 256)"/>
  </g>
</svg>
```

---

## 5. TÍCH HỢP VÀO DỰ ÁN `rustshot` (GIỮ NGUYÊN KPI < 450 KB)

* **Windows:** Nhúng `assets/rustshot.ico` (đã nén < 15 KB) qua `build.rs` sử dụng công cụ `rc.exe` / `windres` thuần (không thêm crate nặng).
* **Linux:** Không nhúng ảnh bitmap vào binary thực thi. Chỉ cài đặt tệp `assets/rustshot.svg` (~2 KB) cùng tệp `rustshot.desktop` vào thư mục hệ thống.