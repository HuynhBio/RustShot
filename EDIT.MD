# RustShot — Kế Hoạch Thiết Kế Công Cụ Chỉnh Sửa Ảnh Tích Hợp (`EDIT.MD`)

Tài liệu thiết kế kiến trúc và lộ trình triển khai **RustShot Editor** — trình chỉnh sửa ảnh gọn nhẹ tích hợp trực tiếp vào `RustShot`, tận dụng tối đa lõi vẽ `DrawCanvas` và các thuật toán xử lý ảnh sẵn có trong `shot-core` mà vẫn tuân thủ tuyệt đối các ràng buộc **Zero-Bloat** (`AGENTS.md`).

---

## 1. Mục tiêu & Ràng buộc kiến trúc (KPIs)

| Hạng mục | Mục tiêu | Cách đạt được |
| :--- | :--- | :--- |
| **Tái sử dụng mã nguồn** | `>= 85%` logic vẽ dùng chung | Nhúng trực tiếp `DrawCanvas` (`crates/shot-core/src/canvas.rs`), `raster.rs`, `filter.rs`, `toolbar.rs` |
| **Phụ thuộc ngoài** | **0 crate mới** | Tiếp tục `#![no_std]` + `#![forbid(unsafe_code)]` ở `shot-core`; Win32/WIC/GDI+DirectWrite (Windows) & X11/Wayland/libpng/FreeType (Linux) |
| **CPU khi nhàn rỗi** | `0.0%` | 100% event-driven (`GetMessageW` / `poll()`), không có render loop 60Hz |
| **RAM khi chỉnh sửa 1080p** | `< 20 MB` | 1 buffer ảnh gốc (`RawImage`) + 1 viewport scratch buffer theo cửa sổ; không nhân bản framebuffer mỗi lần undo |
| **Dung lượng file thực thi** | `<= 1024 KB` (`release-min`) | Hiện tại `~636 KB` (hoặc `~461 KB` với `-Z build-std`); toàn bộ Editor dự kiến chỉ tăng `+35–60 KB` |
| **Khởi động nguội** | `< 20 ms` | Nạp ảnh gốc bằng WIC (Win32) / `libpng` (Linux) trực tiếp vào `RawImage` |

---

## 2. Điểm vào & Hệ thống lệnh (Entry Points)

1. **Từ dòng lệnh (CLI — `crates/shot-app/src/cli.rs`):**
   - `RustShot --edit <đường_dẫn_ảnh>` — mở trực tiếp file ảnh (`.png`, `.jpg`, `.bmp` trên Win32; `.png` trên Linux) vào trình chỉnh sửa.
   - `RustShot --edit clipboard` — lấy ảnh đang có trong Clipboard để chỉnh sửa ngay.
   - `RustShot --edit` (không tham số) — mở ảnh từ Clipboard nếu có, ngược lại mở hộp thoại chọn file gốc của hệ điều hành (`GetOpenFileNameW` / `zenity`/`kdialog`).
   - Kết hợp được với các cờ sẵn có: `--tool`, `--color`, `--size`, `--output <file>`, `--copy`.
2. **Từ giao diện sẵn có:**
   - **Screenshot Overlay:** Thêm nút **Edit** (hoặc phím tắt `Ctrl+E`) trên thanh công cụ để chuyển vùng chọn hiện tại (kèm toàn bộ nét vẽ đã tạo trong `AnnotationStore`!) thẳng sang cửa sổ Editor đầy đủ có Zoom/Pan/Crop/Beautify.
   - **Cửa sổ Ghim ảnh (Pin Window):** Thêm mục chuột phải **Chỉnh sửa (Edit)** để mở ảnh đang ghim vào Editor.
   - **Kéo thả file (Drag & Drop):** Kéo ảnh từ Explorer/Files thả thẳng vào cửa sổ Editor để mở hoặc dán thành lớp ảnh (sticker/overlay).

---

## 3. Kiến trúc tổng thể (Module Map)

```text
crates/
├── shot-core/src/
│   ├── canvas.rs          # [ĐÃ CÓ] DrawCanvas (15 công cụ, OBB xoay/resize, tẩy từng phần,
│   │                      #         <--- text --->, mũi tên 2 đầu, mini-bar Text, Undo/Redo)
│   ├── filter.rs          # [ĐÃ CÓ + MỞ RỘNG] Pixelate, Blur, RemoveBg + thêm:
│   │                      #         crop_image, rotate_90, flip_h/v, resize_bilinear,
│   │                      #         adjust_lut (Brightness/Contrast/Saturation), beautify_frame
│   ├── editor.rs          # [MỚI] EditorState: nhúng `DrawCanvas`, quản lý Viewport (zoom/pan),
│   │                      #       ImageHistory (crop/rotate/resize/beautify), EditorToolbar,
│   │                      #       ImageLayer (dán ảnh từ clipboard), DirtyRegion
│   └── editor_ui.rs       # [MỚI] Layout & Vector UI cho cửa sổ Editor (Top Action Bar,
│                          #       Left/Bottom Tool Rail, Right Inspector thu gọn, Status Bar)
├── shot-platform/src/
│   ├── lib.rs             # [MỞ RỘNG] Thêm `PlatformBackend::run_editor(...)` + `decode_image`
│   ├── win32/
│   │   ├── editor.rs      # [MỚI] Cửa sổ Win32 chuẩn có resize/maximize, WM_DROPFILES,
│   │   │                  #       StretchDIBits / SetDIBitsToDevice, GDI text, WIC load/save
│   │   └── wic.rs         # [ĐÃ CÓ] Tái sử dụng `decode_png` (mở rộng đọc PNG/JPG/BMP qua WIC)
│   └── linux/
│       ├── editor_x11.rs  # [MỚI] Cửa sổ X11 chuẩn (WM-managed, không override_redirect nên
│       │                  #       nhận focus gõ tiếng Việt XIM/XIC tự nhiên!), XShm/XPutImage
│       └── png.rs         # [ĐÃ CÓ] Tái sử dụng `decode_png` & `encode_png`
└── shot-app/src/
    ├── cli.rs             # [MỞ RỘNG] Thêm `Command::Edit(EditSource)`
    └── main.rs            # [MỞ RỘNG] Điều phối `Command::Edit` và chuyển tiếp từ Overlay/Pin
```

---

## 4. Thiết kế giao diện & Tương tác Viewport

Giữ nguyên ngôn ngữ thiết kế tối giản của RustShot (`#181A1F` nền tối, `#23262F` bề mặt nổi, `#EA580C` cam nhấn, `#38BDF8` xanh Select):

```text
┌─────────────────────────────────────────────────────────────────────────┐
│ [Open] [Save] [Save As] [Copy] [Pin]  │  [Undo] [Redo]  │  [100% ▾] [Fit]│  <- Top Bar (38px)
├──────┬────────────────────────────────────────────────────┬─────────────┤
│ Sel  │                                                    │ [Inspector] │
│ Pen  │                                                    │ (tự hiện    │
│ Line │            Canvas Viewport (Zoom / Pan)            │  theo công  │
│ Arr  │      ┌──────────────────────────────────────┐      │  cụ đang    │
│ Dim  │      │     Ảnh đang chỉnh sửa (RawImage)    │      │  chọn:      │
│ Mark │      │   + lớp DrawCanvas (15 công cụ)      │      │  - Màu/Size │
│ Rect │      │   + lớp ImageLayer (dán ảnh phụ)     │      │  - Nét/Đầu  │
│ Circ │      └──────────────────────────────────────┘      │  - Crop/Rot │
│ Num  │                                                    │  - Beautify │
│ Pix  │                                                    │  - Adjust)  │
│ Blur │                                                    │             │
│ Text │                                                    │             │
│ Eras │                                                    │             │
├──────┴────────────────────────────────────────────────────┴─────────────┤
│  1920 × 1080 px  │  Zoom: 100%  │  Tool: Arrow (<->)  │  Con trỏ: x, y  │  <- Status Bar (24px)
└─────────────────────────────────────────────────────────────────────────┘
```

### Hệ tọa độ & Zoom / Pan
- **Biến đổi tọa độ 2 chiều (`Viewport` trong `editor.rs`):**
  - `screen_to_image(sx, sy) -> (ix, iy)` và `image_to_screen(ix, iy) -> (sx, sy)` dựa trên `(pan_x, pan_y, zoom_pct)` với `zoom_pct` từ `25%` đến `400%` (tâm zoom ngay tại vị trí con trỏ chuột khi cuộn `Ctrl + Wheel`).
  - **Pan:** Giữ `Space + Kéo chuột trái` hoặc kéo **Chuột giữa**.
  - **Phím tắt Zoom:** `Ctrl+0` (Fit cửa sổ), `Ctrl+1` (`100%`), `Ctrl++` / `Ctrl+-`.
- **Nền caro trong suốt (Checkerboard):** Vẽ trực tiếp bằng phép XOR tọa độ `(x >> 3) ^ (y >> 3)` (0 byte RAM) phía sau vùng ảnh có kênh alpha (ví dụ sau khi xóa nền hoặc bo góc).
- **Render hiệu năng cao:**
  - Khi `zoom == 100%`: render trực tiếp 1:1 theo `DirtyRegion` giống hệt Screenshot.
  - Khi `zoom != 100%`: render vùng nhìn thấy (`visible_image_rect`) bằng lấy mẫu nearest (`>= 200%` để soi pixel sắc nét) hoặc bilinear (`< 100%` để thu nhỏ mịn không răng cưa).

---

## 5. Lộ trình triển khai theo 5 giai đoạn (Phased Roadmap)

### Giai đoạn E1 — Khung Editor MVP & Tích hợp trọn bộ `DrawCanvas`
- **Mục tiêu:** Mở được ảnh vào cửa sổ riêng có Zoom/Pan, vẽ đủ 15 công cụ sẵn có và xuất ảnh.
- **Công việc:**
  1. Tạo `crates/shot-core/src/editor.rs` chứa `EditorState` (nhúng `pub canvas: DrawCanvas`, `Viewport`, `EditorAction`, `EditorHit`).
  2. Tạo `crates/shot-core/src/editor_ui.rs` vẽ Top Bar, Left Tool Rail (tái sử dụng icon vector từ `toolbar.rs`), Status Bar, và tái sử dụng popup bảng màu/style theo từng công cụ.
  3. Hiện thực cửa sổ gốc trên Windows (`win32/editor.rs`) và Linux X11 (`linux/editor_x11.rs`) — dùng cửa sổ bình thường do WM quản lý (hỗ trợ resize, maximize, gõ tiếng Việt IME/XIM tự nhiên).
  4. Nối CLI `--edit [file|clipboard]` trong `shot-app` và nút chuyển từ Screenshot Overlay → Editor (giữ nguyên toàn bộ `AnnotationStore` đã vẽ).
  5. Xuất kết quả: **Save** (ghi đè file gốc hoặc lưu vào `output/`), **Save As**, **Copy Clipboard**, **Pin**.
- **Cổng kiểm chứng E1:** Mở ảnh PNG 1080p, vẽ/xoay/tẩy/gõ `<--- text --->`, Zoom 50%–200%, Pan, Lưu file & Copy clipboard thành công trên Windows + `cargo check-linux` 0 lỗi, binary `<= 690 KB`.

### Giai đoạn E2 — Biến đổi hình học ảnh (Crop, Rotate, Flip, Resize)
- **Mục tiêu:** Xử lý cắt ghép cơ bản ngay trong Editor không cần mở phần mềm ngoài.
- **Công việc:**
  1. **Crop tương tác:** Kéo khung cắt ngay trên ảnh với 8 tay nắm, hỗ trợ khóa tỉ lệ (`Free`, `1:1`, `16:9`, `4:3`, `9:16`), tự động dịch tọa độ toàn bộ `Annotation` trong `DrawCanvas` theo khung cắt mới!
  2. **Rotate 90° CW / CCW & Flip Ngang / Dọc:** Thuật toán xoay/lật in-place hoặc 1-pass trên `RawImage`, đồng bộ xoay/lật toàn bộ annotation đang có.
  3. **Resize ảnh:** Thuật toán nội suy Bilinear thuần số nguyên (`fixed-point 16.16`) trong `filter.rs`, cho nhập `W × H` với tùy chọn khóa tỉ lệ.
  4. **History Undo/Redo 2 tầng:** Tầng nhẹ `AnnotationStore` (O(1) từng nét vẽ) + tầng snapshot ảnh cho các thao tác biến đổi pixel (`Crop`/`Rotate`/`Resize`) giới hạn tối đa `5` bước để giữ RAM thấp.
- **Cổng kiểm chứng E2:** Unit test kiểm chứng tọa độ `Crop` + `Rotate 90°` + `Resize` chính xác từng pixel, Undo khôi phục nguyên vẹn ảnh gốc.

### Giai đoạn E3 — Làm đẹp ảnh chụp (Beautifier / Presentation Frame)
- **Mục tiêu:** Tạo ảnh chụp màn hình chuyên nghiệp sẵn sàng đăng tài liệu/mạng xã hội ngay trong 1 cú click.
- **Công việc (100% thuần `#![no_std]` trong `shot-core/src/filter.rs`):**
  1. **Padding & Nền (Background):** Thêm viền đệm (`0..128 px`) với 6–8 preset nền Gradient 2 màu mượt (tính theo công thức tuyến tính cố định điểm, 0 asset ảnh ngoài) hoặc màu đơn sắc / trong suốt.
  2. **Bo góc ảnh (Rounded Corners):** Tái sử dụng SDF bo góc sẵn có (`apply_rounded_window_mask_premul`).
  3. **Đổ bóng mềm (Drop Shadow):** Tái sử dụng thuật toán 2-pass separable box blur trên mặt nạ alpha của khung ảnh.
  4. **Khung cửa sổ giả lập (tùy chọn):** Thanh tiêu đề tối giản với 3 chấm màu hoặc viền mảnh 1px.
- **Cổng kiểm chứng E3:** Render khung Beautifier 1080p `< 15 ms`, xuất PNG trong suốt chuẩn alpha, unit test kiểm tra bo góc + đổ bóng không bị cắt viền.

### Giai đoạn E4 — Công cụ thông minh & Dán lớp ảnh (Layers / Adjustments)
- **Mục tiêu:** Khai thác tối đa các bộ lọc & OCR có sẵn của RustShot.
- **Công việc:**
  1. **Chỉnh màu nhanh bằng LUT 256 phần tử (`< 1 KB` code):** Brightness, Contrast, Saturation, Grayscale, Invert — tính trước bảng tra `[u8; 256]` và áp dụng 1-pass siêu nhanh.
  2. **Tích hợp nút Xóa nền (`RemoveBg`) & OCR:** Gọi thẳng `compute_bg_remove_mask_with_algo` (`MultiCueV3` / `CbCr` / `RGB`) và `run_ocr` sẵn có ngay trên ảnh trong Editor.
  3. **Dán ảnh từ Clipboard (`Ctrl+V` — Sticker / Image Overlay):** Cho phép dán một ảnh phụ lên trên ảnh chính, di chuyển/resize/xoay bằng chính khung OBB của `DrawCanvas` (chụp ghép 2 ảnh cực tiện!).
- **Cổng kiểm chứng E4:** Dán ảnh phụ, di chuyển/resize/xoay, chạy RemoveBg & OCR ngay trong Editor, xuất ảnh hoàn chỉnh.

### Giai đoạn E5 — Hoàn thiện UX, Đa định dạng & Kiểm toán KPI
- **Mục tiêu:** Trải nghiệm mượt mà ngang các trình edit chuyên dụng nhưng nhẹ gấp 20–50 lần.
- **Công việc:**
  1. **Drag & Drop file:** Hỗ trợ `WM_DROPFILES` (Windows) và `Xdnd` (Linux X11).
  2. **Xuất đa định dạng:** PNG (mặc định), JPEG (chỉnh chất lượng `70–95%` qua WIC trên Windows), BMP (pure Rust encoder ~40 dòng).
  3. **Cảnh báo đóng khi chưa lưu (`dirty_unsaved`)** và tùy chọn ghi nhớ trạng thái Editor trong `rustshot.ini`.
  4. **Kiểm toán KPI toàn diện:** Đo lại thời gian khởi động, RAM 1080p, CPU idle `0.0%`, và dung lượng binary `release-min` (mục tiêu `< 750 KB` bản thường, `< 520 KB` bản `-Z build-std`).

---

## 6. Ước lượng tác động lên dung lượng Binary & Bộ nhớ

| Giai đoạn | Tăng dung lượng `release-min` ước tính | Tổng ước tính (`release-min` thường / `-Z build-std`) |
| :--- | :---: | :---: |
| Hiện tại (sau gộp `DrawCanvas`) | — | `636 KB` / `~465 KB` |
| Sau E1 (Editor Shell + Win32/X11) | `+25–35 KB` | `~665 KB` / `~495 KB` |
| Sau E2 (Crop / Rotate / Flip / Resize) | `+8–12 KB` | `~675 KB` / `~505 KB` |
| Sau E3 (Beautifier: Gradient / Shadow) | `+6–10 KB` | `~685 KB` / `~515 KB` |
| Sau E4–E5 (LUT / Image Layer / DnD) | `+10–15 KB` | `~700 KB` / `~530 KB` |

→ Toàn bộ 5 giai đoạn vẫn nằm **rất xa dưới trần KPI `1024 KB` (1 MB)**!

---

## 7. Điểm cần chốt trước khi bắt đầu code (Giai đoạn E1)

1. **Vị trí thanh công cụ trong cửa sổ Editor:** Bạn thích thanh công cụ vẽ nằm **dọc bên trái** (giống Paint.NET / Photoshop / Snagit) hay **nằm ngang phía trên/dưới** (giống giao diện Screenshot hiện tại của RustShot)?
2. **Thứ tự ưu tiên sau E1:** Bạn muốn làm **E2 (Crop/Rotate/Resize)** trước hay **E3 (Beautifier: nền gradient, bo góc, đổ bóng)** trước?
3. **Khi bấm nút Edit từ Screenshot:** Bạn muốn nút Edit hiện sẵn trên thanh công cụ Screenshot hay gọi bằng phím tắt `Ctrl+E` để giữ thanh công cụ Screenshot gọn gàng?
