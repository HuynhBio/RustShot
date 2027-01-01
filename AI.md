# RUSTSHOT — ĐẶC TẢ KỸ THUẬT & KẾ HOẠCH PHÁT TRIỂN TÍNH NĂNG AI (TÁCH NỀN & QUÉT OCR TRÊN CPU)

> **Mục tiêu:** Tích hợp **AI Tách nền (Remove Background)** và **AI Quét chữ (OCR đa ngôn ngữ)** chạy tối ưu trên **CPU** cho cả **Windows & Linux**, giữ nguyên triết lý **Zero-Bloat**: file thực thi `RustShot.exe` / `RustShot` **bắt buộc `< 450 KB`** (không tính thư viện động & file model rời), `0 MB` RAM khi nghỉ, `0` crate Rust AI/ML nặng.
>
> **Tài liệu liên quan:** [AGENTS.md](AGENTS.md) · [rustshot.md](rustshot.md) · [record.md](record.md)

---

## 1. CHỈ TIÊU KỸ THUẬT & RÀNG BUỘC TOÀN CỤC (GLOBAL CONSTRAINTS)

| Chỉ số / Ràng buộc | Ngưỡng bắt buộc (KPI Gate) | Ghi chú thực thi |
| :--- | :--- | :--- |
| **Kích thước binary (`release-min`)** | **`< 450 KB`** (mục tiêu `~290–320 KB`) | Hiện tại `266.5 KB`; tổng mã AI tăng thêm không quá `+55 KB`. Không nhúng model vào binary. |
| **Crate ngoài được phép** | **0 crate mới** (`windows-sys` sẵn có trên Win; `dlopen` trên Linux) | **CẤM TUYỆT ĐỐI:** `ort`, `tract`, `candle`, `burn`, `onnxruntime`, `tesseract`, `ocrs`, `image`, `reqwest`, `serde`. |
| **Cô lập `shot-core`** | `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]` | Chứa 100% tiền xử lý tensor, resize bilinear, hậu xử lý DBNet, giải mã CTC UTF-8, cấu hình `[AI]`. |
| **Cô lập `shot-platform`** | `#[cfg(windows)]` & `#[cfg(target_os = "linux")]` | Nạp động `onnxruntime` qua `LoadLibraryW` / `dlopen`, WinRT `Windows.Media.Ocr`, tải model qua `WinHTTP` / `libcurl`. |
| **Cold Start & Idle RAM** | **`< 15 ms`** · **`0 MB` Idle RAM** | **Lazy Load 100%:** Tuyệt đối không nạp `onnxruntime` khi mở app chụp/vẽ/quay thông thường. |
| **Tốc độ suy luận trên CPU** | Tách nền Lite `< 250 ms`, Standard `< 700 ms`; OCR `< 500 ms` | Bật `ORT_ENABLE_ALL`, giới hạn `1..=4` luồng CPU, tắt `CpuMemArena` để trả RAM ngay sau khi chạy. |
| **Không dùng `std::fmt`** | `0` macro `format!` / `println!` ở bản release | Mọi log tiến trình tải model & xuất văn bản OCR ghi thẳng qua helper ASCII + API hệ điều hành. |

---

## 2. QUYẾT ĐỊNH SẢN PHẨM & TRẢI NGHIỆM NGƯỜI DÙNG (UX SPEC)

### 2.1. Ba gói mô hình CPU & Tùy chỉnh trong Cài đặt (`[AI]`)
Người dùng có thể chọn gói mô hình và từng engine độc lập trong **`RustShot --setting`** hoặc mục `[AI]` của `rustshot.ini`:

| Gói (`ai_profile`) | Mô hình Tách nền (`bg_engine`) | Mô hình OCR (`ocr_engine`) | Tổng dung lượng model | Đối tượng tối ưu |
| :--- | :--- | :--- | :---: | :--- |
| **`lite`** *(Siêu nhẹ)* | `u2netp-int8.onnx` (`320×320`, ~4.7 MB) | `ppocr_v5_det_int8.onnx` (~4.5 MB) + `ppocr_v5_latin_vi_rec_int8.onnx` (~8.5 MB) + `dict_vi_en.txt` | **~18 MB** (+ ORT ~13 MB) | Máy văn phòng yếu, cần phản hồi gần như tức thì (`~150–300 ms`). |
| **`standard`** *(Mặc định)* | `rmbg-1.4-int8.onnx` (`1024×1024`, ~44 MB) | `ppocr_v5_det_int8.onnx` (~4.5 MB) + `vietocr_ppv5_rec_int8.onnx` (~12 MB) + dự phòng **Windows Native OCR** (`0 MB`) | **~61 MB** (+ ORT ~13 MB) | Cân bằng tốt nhất: tách tóc/viền vật thể phức tạp sắc nét & đọc dấu Tiếng Việt chuẩn xác. |
| **`multilingual`** *(Đa ngôn ngữ)* | `rmbg-1.4-int8.onnx` (`1024×1024`, ~44 MB) | `ppocr_v5_det_int8.onnx` (~4.5 MB) + `ppocr_v5_cjk_multi_rec_int8.onnx` (~16 MB) + `dict_multi_cjk.txt` | **~65 MB** (+ ORT ~13 MB) | Quét tài liệu hỗn hợp **Việt + Anh + Trung / Nhật / Hàn (CJK)**. |

- **Tùy chỉnh độc lập trong Cài đặt (`RustShot --setting`):**
  - **BG Engine:** `Auto` (ưu tiên `RMBG-1.4` → `U2-Netp` → `Thuật toán V2`) · `Lite (U2-Netp)` · `Quality (RMBG-1.4)` · `Fast Algo V2` (không dùng AI).
  - **OCR Engine:** `Auto` (ưu tiên ONNX theo gói → Windows Native OCR) · `Việt / Anh` · `Đa ngôn ngữ (VI/EN/CJK)` · `OS Native` (chỉ Windows).

### 2.2. Nút Tách nền hợp nhất (`ToolbarButton::RemoveBg`)
- **Giữ duy nhất 1 nút Tách nền** trên thanh công cụ chụp ảnh:
  - **Bấm chuột trái bình thường:**
    - Nếu có model AI (và `bg_engine != algo_v2`): chạy AI Tách nền 1 lần duy nhất cho vùng chọn hiện tại, lưu cache mặt nạ alpha và xoay vòng **`AI Trong suốt (Checkerboard) → AI Nền trắng (#FFFFFF) → Tắt`**. Chuyển từ Trong suốt sang Nền trắng tốn **`0 ms`** nhờ dùng lại cache mask.
    - Nếu chưa cài model AI (hoặc chọn `Fast Algo V2`): tự động chạy **Thuật toán tách nền V2 thuần `#![no_std]`** (`< 5 ms`, cuộn chuột chỉnh Tolerance `8..=120`) mà không báo lỗi chặn luồng.
  - **Giữ `Shift` + Bấm nút Tách nền:** Ép dùng **Thuật toán tách nền V2 tức thì** ngay cả khi máy đã cài model AI (tiện cho icon/sơ đồ nền trơn cần tốc độ tức thì & cuộn chuột chỉnh ngưỡng).

### 2.3. Nút Quét chữ OCR (`ToolbarButton::Ocr` & Phím tắt)
- Thêm 1 nút **OCR** (`[T]` trong khung quét) trên thanh công cụ và hành động phím tắt tùy chỉnh trong `RustShot shortcut` (mặc định `Ctrl+E`).
- **Bấm chuột trái / Nhấn phím tắt:**
  - Quét OCR trên vùng đang chọn → **sao chép thẳng văn bản UTF-8 vào Clipboard**, in nội dung ra `stdout` và **thoát ngay lập tức (`0 MB` RAM)**.
- **Giữ `Shift` + Bấm nút OCR (hoặc `Ctrl+Shift+E`):**
  - Mở **Cửa sổ Xem & Chỉnh sửa kết quả OCR** (`560×360` HiDPI, không viền thừa) hiển thị toàn bộ văn bản vừa quét để người dùng rà soát, sửa chữ, chọn một đoạn rồi bấm **`Copy`**, **`Lưu .txt`**, hoặc **`Đóng (Esc)`**.

### 2.4. Phân phối & Quản lý Model (`RustShot ai ...` + Offline Portable)
- **Thứ tự tìm thư mục `models/`:**
  1. `models_dir` chỉ định rõ trong `rustshot.ini` (nếu có).
  2. `<thư_mục_chứa_RustShot>/models/` (**Chế độ Portable** — chỉ cần chép thư mục `models/` đi kèm USB).
  3. `%APPDATA%\RustShot\models\` (Windows) hoặc `~/.local/share/rustshot/models/` (Linux).
- **Lệnh dòng lệnh quản lý AI:**
  - `RustShot ai status`: Kiểm tra trạng thái `onnxruntime`, các model đã cài, đường dẫn `models/` và Windows Native OCR.
  - `RustShot ai install [lite | standard | multilingual]`: Tải tự động `onnxruntime` đúng OS/kiến trúc + bộ model đã chọn qua `WinHTTP` (Windows) / `libcurl` (Linux) kèm thanh tiến trình ASCII, tải vào file `.part`, kiểm tra kích thước & mã băm SHA-256 trước khi đổi tên hoàn tất.
  - `RustShot ai remove`: Xóa gọn thư mục `models/` để thu hồi dung lượng ổ cứng.
- **Chép thủ công Offline:** Người dùng tải gói `.zip` hoặc các file `.onnx` + `onnxruntime.dll`/`.so` thả thẳng vào `models/` là nhận ngay, không cần chạy lệnh cài.

---

## 3. KIẾN TRÚC MODULE & PHÂN BỔ TỆP (FILE STRUCTURE)

```text
crates/
├── shot-core/src/
│   ├── ai.rs                  # [MỚI] Cấu hình AiProfile/BgEngine/OcrEngine, tiền xử lý tensor (resize bilinear,
│   │                          #       normalize NCHW f32), hậu xử lý mask AI, DBNet box detector, đọc thứ tự dòng,
│   │                          #       CTC greedy UTF-8 decoder, SHA-256 thuần #![no_std] kiểm tra file model.
│   ├── filter.rs              # [SỬA] Mở rộng BgRemoveMask nhận mask từ cả AI lẫn Algo V2 + khử viền màu chung.
│   ├── ini.rs                 # [SỬA] Đọc/ghi section [AI] (ai_profile, bg_engine, ocr_engine, models_dir).
│   ├── settings_bar.rs        # [SỬA] Thêm hàng điều khiển AI gọn nhẹ trong cửa sổ Settings (Profile, BG, OCR, Install).
│   ├── shortcuts.rs           # [SỬA] Thêm ShortcutAction::Ocr (Ctrl+E) và ShortcutAction::RemoveBg (Ctrl+B).
│   ├── toolbar.rs             # [SỬA] Thêm ToolbarButton::Ocr + icon SDF + tooltip EN/VI phân biệt AI / Shift:V2.
│   └── state.rs               # [SỬA] Thêm OverlayAction::Ocr { rect, preview } & OverlayAction::AiRemoveBg;
│                              #       xử lý giữ Shift trên nút RemoveBg và nút Ocr.
│
├── shot-platform/src/
│   ├── lib.rs                 # [SỬA] Bổ sung hàm AI/OCR/Download vào trait PlatformBackend.
│   ├── ort.rs                 # [MỚI] Định nghĩa C ABI tối giản của ONNX Runtime (OrtApiBase, OrtApi v17+, ~18 slot hàm)
│   │                          #       dùng chung cho Windows (ORTCHAR_T = u16) & Linux (ORTCHAR_T = u8).
│   ├── ai_exec.rs             # [MỚI] Điều phối nạp lười OrtRuntime, chạy suy luận RMBG-1.4 / U2-Netp & PP-OCR det+rec.
│   ├── win32/
│   │   ├── ocr_winrt.rs       # [MỚI] Gọi Windows.Media.Ocr (WinRT COM IActivationFactory) — dự phòng 0 MB model.
│   │   ├── ocr_dialog.rs      # [MỚI] Cửa sổ xem/sửa văn bản OCR (Win32 EDIT UTF-16 + Copy / Save .txt).
│   │   └── http.rs            # [SỬA] Thêm hàm download_https_to_file (streaming chunk qua winhttp.dll, không ăn RAM).
│   └── linux/
│       ├── ocr_dialog.rs      # [MỚI] Cửa sổ xem/sửa văn bản OCR trên Linux (Wayland/X11 + FreeType + Copy/Save).
│       └── http.rs            # [SỬA] Thêm hàm download_https_to_file qua libcurl.so.4 (CURLOPT_WRITEFUNCTION).
│
└── shot-app/src/
    ├── cli.rs                 # [SỬA] Phân tích lệnh `RustShot ai [status | install [profile] | remove]`.
    ├── ai_cmd.rs              # [MỚI] Thực thi tải model, kiểm tra SHA-256, in trạng thái AI ra stdout.
    └── main.rs                # [SỬA] Xử lý luồng OverlayAction::Ocr & yêu cầu AI RemoveBg trong vòng đời chụp.
```

---

## 4. CÁC ĐIỂM RỦI RO TRỌNG TÂM (REVIEW FOCUS — 5 FAILURE MODES)

Mọi task triển khai bắt buộc có kiểm thử hoặc chốt chặn cho 5 tình huống thực tế dễ gây lỗi nhất sau:

1. **Khác biệt kiểu chuỗi `ORTCHAR_T` giữa Windows và Linux trong C API của ONNX Runtime:**
   - `CreateSession` nhận đường dẫn model kiểu `*const u16` (UTF-16 null-terminated) trên Windows nhưng `*const u8` (UTF-8 null-terminated) trên Linux. Sai kiểu sẽ gây lỗi không mở được file hoặc crash bộ nhớ khi đường dẫn Windows có tiếng Việt/khoảng trắng.
2. **File `.onnx` hoặc `onnxruntime` tải dở dang, sai phiên bản hoặc bị hỏng:**
   - Luôn tải vào `<tên_file>.part`, kiểm tra SHA-256 khớp manifest trước khi rename; nếu `OrtGetApiBase()` trả về null hoặc phiên bản `< 17`, hoặc `CreateSession` trả về `OrtStatus != null`, phải giải phóng `OrtStatus` sạch sẽ và tự động fallback sang Thuật toán V2 (với Tách nền) hoặc Windows Native OCR / thông báo mã lỗi gọn (với OCR), **tuyệt đối không panic/abort**.
3. **Vùng chọn cực nhỏ, tỷ lệ dị thường hoặc không có chữ (vd: `6×6 px` hoặc vùng màu trơn):**
   - Kiểm tra `crop.w >= 8 && crop.h >= 8`; khi DBNet không tìm thấy khung chữ nào (`boxes.is_empty()`), trả về chuỗi rỗng an toàn mà không chia cho 0 hay gọi model Recognition.
4. **Thứ tự đọc văn bản nhiều dòng / nhiều cột & giải mã dấu Tiếng Việt / CJK:**
   - Sắp xếp các box chữ theo nhóm dòng ngang (`|cy_a - cy_b| <= min(h_a, h_b) / 2` thì xếp trái-sang-phải cách nhau bởi dấu cách `' '`, khác dòng nối bằng `'\n'`); bộ giải mã CTC phải bỏ token `0` (blank), gộp token trùng liên tiếp, và kiểm tra biên chỉ số từ điển (`idx < dict.len()`) để không bao giờ đọc lố mảng.
5. **Đỉnh RAM khi chạy model lớn (`RMBG-1.4` `1024×1024`) và thao tác đổi chế độ liên tục:**
   - Tắt `CpuMemArena` (`DisableCpuMemArena`) trên `OrtSessionOptions` để ONNX Runtime không giữ lại hàng trăm MB RAM sau khi đóng session; cache `BgRemoveMask` theo `(selection, engine)` để bấm chuyển `Trong suốt ↔ Nền trắng` không chạy lại model lần 2.

---

## 5. KẾ HOẠCH TRIỂN KHAI TỪNG BƯỚC (IMPLEMENTATION TASKS)

> Mỗi Task là một lát cắt hoàn chỉnh, tự kiểm thử độc lập, kiểm tra chéo cả Windows + Linux (`cargo check-linux`) và đo kích thước `release-min` `< 450 KB` trước khi sang Task kế tiếp.

---

### Task 1: Cấu hình `[AI]`, Lõi Tiền/Hậu xử lý `#![no_std]` & Kiểm tra SHA-256 (`shot-core`)

**Files:**
- Create: `crates/shot-core/src/ai.rs`
- Modify: `crates/shot-core/src/lib.rs`, `crates/shot-core/src/ini.rs`

**Interfaces:**
- Produces (`shot_core::ai`):
  - `pub enum AiProfile { Lite, Standard, Multilingual }`
  - `pub enum BgEnginePref { Auto, LiteU2NetP, QualityRmbg14, FastAlgoV2 }`
  - `pub enum OcrEnginePref { Auto, ViEn, MultilingualCjk, OsNative }`
  - `pub struct AiConfig { pub profile: AiProfile, pub bg_engine: BgEnginePref, pub ocr_engine: OcrEnginePref, pub models_dir: String }`
  - `pub fn preprocess_rgb_nchw(img: &RawImage, crop: Rect, dst_w: u32, dst_h: u32, mean: [f32; 3], std: [f32; 3]) -> Vec<f32>`
  - `pub fn upsample_matte_bilinear(matte: &[f32], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8>`
  - `pub fn extract_dbnet_text_boxes(prob: &[f32], map_w: u32, map_h: u32, orig_w: u32, orig_h: u32, thresh: f32) -> Vec<Rect>`
  - `pub fn sort_boxes_reading_order(boxes: &mut [Rect])`
  - `pub fn ctc_greedy_decode_utf8(logits: &[f32], time_steps: usize, num_classes: usize, vocab: &[&str]) -> String`
  - `pub fn sha256_digest(data: &[u8]) -> [u8; 32]`

- [ ] **Step 1: Viết bộ unit test trong `crates/shot-core/src/ai.rs` & `ini.rs`**
  - Test `sha256_digest(b"abc")` khớp vector chuẩn NIST (`ba7816bf...`).
  - Test `preprocess_rgb_nchw` & `upsample_matte_bilinear` với vùng chọn nhỏ (`8×8`) và không vuông (`200×60`), đảm bảo giá trị alpha nằm gọn trong `0..=255`.
  - Test `extract_dbnet_text_boxes` + `sort_boxes_reading_order` trên bản đồ xác suất giả lập gồm 2 dòng × 2 từ (kiểm tra thứ tự từ trái sang phải, trên xuống dưới, và trả về `Vec::new()` khi map toàn `0.0`).
  - Test `ctc_greedy_decode_utf8` với chuỗi Tiếng Việt `"Xin chào Việt Nam"` và chữ CJK `"你好"`, bao gồm token blank (`0`), token lặp liên tiếp và chỉ số vượt quá `vocab.len()`.
  - Test roundtrip `[AI]` trong `ini.rs` (`parse_ini` ↔ `serialize_ini`).
- [ ] **Step 2: Chạy `cargo test -p shot-core` xác nhận test mới fail/chưa định nghĩa trước khi viết thân hàm**
- [ ] **Step 3: Cài đặt `crates/shot-core/src/ai.rs` và mở rộng `AppConfig` (`pub ai: AiConfig`) trong `ini.rs`**
  - Tuân thủ tuyệt đối `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]`, 0 `core::fmt`.
- [ ] **Step 4: Xác minh `cargo test -p shot-core` & `cargo check-linux`**
  - Kỳ vọng: Toàn bộ test pass, 0 warning.

---

### Task 2: Tầng Nạp động ONNX Runtime C API (`LoadLibraryW` / `dlopen`) & Thực thi Model CPU (`shot-platform`)

**Files:**
- Create: `crates/shot-platform/src/ort.rs`, `crates/shot-platform/src/ai_exec.rs`
- Modify: `crates/shot-platform/src/lib.rs`, `crates/shot-platform/src/win32/mod.rs`, `crates/shot-platform/src/linux/mod.rs`

**Interfaces:**
- Consumes: `shot_core::ai::*`, `shot_core::filter::BgRemoveMask`
- Produces:
  - `OrtSessionRunner::load(ort_lib_path: &str, model_path: &str, threads: u32) -> Result<Self, i32>`
  - `OrtSessionRunner::run_f32_1in_1out(&mut self, input_name: &CStr, shape: &[i64], data: &[f32], output_name: &CStr) -> Result<(Vec<i64>, Vec<f32>), i32>`
  - `PlatformBackend::ai_remove_background(&self, img: &RawImage, crop: Rect, cfg: &AiConfig) -> Result<Option<BgRemoveMask>, i32>`
  - `PlatformBackend::has_ai_bg_model(&self, cfg: &AiConfig) -> bool`

- [ ] **Step 1: Viết unit test kiểm tra xử lý thiếu thư viện / đường dẫn model hỏng an toàn**
  - Test gọi `OrtSessionRunner::load` với đường dẫn không tồn tại hoặc file rác `.onnx` (16 byte ngẫu nhiên) trả về `Err(err::ERR_LIBRARY_LOAD)` / `Err(err::ERR_ENCODE_FAILED)` sạch sẽ, không crash.
  - Test phân giải đường dẫn Portable (`<exe_dir>/models`) ưu tiên trước `%APPDATA%` / `~/.local/share` và chuyển đổi đúng `ORTCHAR_T` (`Vec<u16>` UTF-16 trên Windows, `CString` UTF-8 trên Linux).
- [ ] **Step 2: Triển khai `ort.rs` và `ai_exec.rs` cho `RMBG-1.4` (`1024×1024`) & `U2-Netp` (`320×320`)**
  - Khai báo chuẩn bảng vtable `OrtApi` (`ORT_API_VERSION = 17`), luôn giải phóng `OrtStatusPtr` khi lỗi, cấu hình `DisableCpuMemArena` + `SetIntraOpNumThreads(1..=4)` + `ORT_ENABLE_ALL`.
  - Chuẩn hóa hậu xử lý min-max `(val - min) / (max - min + 1e-6)` cho output matte trước khi `upsample_matte_bilinear`.
- [ ] **Step 3: Kiểm tra biên dịch chéo & đo dung lượng**
  - Run: `cargo test --workspace`, `cargo check-linux`, `.\scripts\build.ps1 -SkipTests`
  - Kỳ vọng: Binary `< 450 KB` (ước tính `~280 KB`), 0 warning.

---

### Task 3: Kết nối AI Tách nền vào Nút `RemoveBg` Hợp nhất (Ưu tiên AI + `Shift` V2 + Fallback)

**Files:**
- Modify: `crates/shot-core/src/state.rs`, `crates/shot-core/src/toolbar.rs`, `crates/shot-core/src/shortcuts.rs`, `crates/shot-platform/src/win32/window.rs`, `crates/shot-platform/src/linux/overlay_x11.rs`, `crates/shot-platform/src/linux/overlay_wayland.rs`, `crates/shot-app/src/main.rs`, `crates/shot-app/src/pin.rs`

**Interfaces:**
- Consumes: `PlatformBackend::ai_remove_background`, `PlatformBackend::has_ai_bg_model`
- Produces:
  - `AppState::bg_remove_uses_ai: bool`, `AppState::bg_remove_needs_ai: bool`
  - `ShortcutAction::RemoveBg` (mặc định `Ctrl+B`)
  - Khi xuất ảnh (`bake_export_with_bg_remove`), nếu `state.bg_remove_mask` đã được tính sẵn bởi AI cho đúng `rect`, dùng trực tiếp mask AI đó thay vì gọi lại BFS V2!

- [ ] **Step 1: Viết unit test máy trạng thái `AppState` cho nút `RemoveBg`**
  - Khi `ai_bg_available == true`: bấm thường bật `bg_remove_uses_ai = true` (`Transparent` → `White` → `Off`, lần 2 giữ nguyên mask AI đã cache); giữ `Shift` + bấm ép `bg_remove_uses_ai = false` (dùng thuật toán V2).
  - Khi `ai_bg_available == false`: bấm thường dùng thẳng thuật toán V2 không lỗi.
- [ ] **Step 2: Cập nhật `state.rs`, `toolbar.rs`, `raster.rs` và 3 vòng lặp overlay (Win32 / X11 / Wayland)**
  - Khi `state.bg_remove_needs_ai` bật, vòng lặp platform đổi con trỏ sang trạng thái chờ (`IDC_WAIT` / watch cursor), gọi `ai_remove_background`, gán kết quả vào `state.bg_remove_mask` (nếu lỗi tự hạ xuống `compute_bg_remove_mask` V2), rồi vẽ lại `DirtyRect`.
- [ ] **Step 3: Chạy `cargo test --workspace` & `cargo check-linux`**
  - Kỳ vọng: Toàn bộ test pass, chuyển đổi `AI Trong suốt ↔ AI Trắng` tức thì `0 ms`.

---

### Task 4: Pipeline Quét OCR Đa nền tảng (ONNX `PP-OCRv5` / `VietOCR` + Dự phòng `Windows.Media.Ocr`) & Cửa sổ Xem/Sửa

**Files:**
- Create: `crates/shot-platform/src/win32/ocr_winrt.rs`, `crates/shot-platform/src/win32/ocr_dialog.rs`, `crates/shot-platform/src/linux/ocr_dialog.rs`
- Modify: `crates/shot-platform/src/ai_exec.rs`, `crates/shot-platform/src/lib.rs`, `crates/shot-core/src/toolbar.rs`, `crates/shot-core/src/shortcuts.rs`, `crates/shot-core/src/state.rs`, `crates/shot-app/src/main.rs`

**Interfaces:**
- Consumes: `extract_dbnet_text_boxes`, `sort_boxes_reading_order`, `ctc_greedy_decode_utf8`, `OrtSessionRunner`
- Produces:
  - `ToolbarButton::Ocr`, `ShortcutAction::Ocr` (mặc định `Ctrl+E`)
  - `OverlayAction::Ocr { rect: Rect, preview: bool }`
  - `PlatformBackend::recognize_text(&self, img: &RawImage, crop: Rect, cfg: &AiConfig) -> Result<String, i32>`
  - `PlatformBackend::run_ocr_preview_dialog(&self, initial_text: &str, default_dir: &str, lang: Language) -> Result<(), i32>`

- [ ] **Step 1: Viết unit test cho luồng nút `ToolbarButton::Ocr` & phím tắt**
  - Bấm `ToolbarButton::Ocr` không giữ `Shift` trả về `OverlayAction::Ocr { rect, preview: false }`.
  - Giữ `Shift` + bấm `ToolbarButton::Ocr` trả về `OverlayAction::Ocr { rect, preview: true }`.
  - Kiểm tra icon `ToolbarButton::Ocr` vẽ đủ pixel rõ nét trong test `all_sdf_icons_render_distinct_pixels`.
- [ ] **Step 2: Triển khai suy luận OCR trong `ai_exec.rs` + dự phòng `ocr_winrt.rs` trên Windows**
  - Bước Detection: resize cạnh dài bội số `32` (tối đa `960 px`), chạy `ocr_det.onnx`, trích xuất & sắp xếp các dòng chữ.
  - Bước Recognition: cắt từng dòng chữ (chiều cao chuẩn `48 px`), chạy `ocr_rec.onnx` + `ctc_greedy_decode_utf8` với file từ điển UTF-8 tương ứng (`dict_vi_en.txt` hoặc `dict_multi_cjk.txt`).
  - Dự phòng Windows (`ocr_winrt.rs`): gọi COM `Windows.Media.Ocr.OcrEngineStatics::TryCreateFromUserProfileLanguages` khi chưa có model ONNX hoặc khi `ocr_engine = os_native`.
- [ ] **Step 3: Triển khai cửa sổ xem/sửa văn bản OCR (`ocr_dialog.rs`) & nối vào `shot-app/src/main.rs`**
  - `preview == false`: copy thẳng chuỗi UTF-8 vào Clipboard (`copy_text_to_clipboard`), ghi ra `stdout` và thoát ngay (`0 MB` RAM).
  - `preview == true`: mở hộp thoại xem/sửa UTF-8 có các nút `Copy`, `Save .txt`, `Close (Esc)`.
- [ ] **Step 4: Kiểm tra biên dịch, test & KPI Gate**
  - Run: `cargo test --workspace`, `cargo check-linux`, `.\scripts\build.ps1 -SkipTests`
  - Kỳ vọng: Binary `< 450 KB` (ước tính `~305 KB`).

---

### Task 5: Lệnh `RustShot ai [status | install | remove]` & Giao diện tùy chỉnh AI trong Cài đặt (`--setting`)

**Files:**
- Create: `crates/shot-app/src/ai_cmd.rs`
- Modify: `crates/shot-app/src/cli.rs`, `crates/shot-app/src/main.rs`, `crates/shot-platform/src/win32/http.rs`, `crates/shot-platform/src/linux/http.rs`, `crates/shot-core/src/settings_bar.rs`, `crates/shot-platform/src/win32/settings.rs`, `crates/shot-platform/src/linux/settings.rs`

**Interfaces:**
- Produces:
  - `PlatformBackend::download_url_to_file(&self, url: &str, dest_part_path: &str, on_progress: &mut dyn FnMut(u64, u64)) -> Result<(), i32>`
  - CLI `Command::Ai { action: AiCliAction }` (`Status`, `Install(Option<AiProfile>)`, `Remove`)
  - Dòng điều khiển AI trong cửa sổ `RustShot --setting`: chọn `Profile (Lite / Standard / Multi)`, `BG (Auto / Lite / Quality / Fast V2)`, `OCR (Auto / VI-EN / Multi-CJK / Native)` và nút `Install Models`.

- [ ] **Step 1: Viết unit test cho CLI parser & Settings UI hit-test**
  - Test `parse_args` nhận đúng `RustShot ai status`, `RustShot ai install`, `RustShot ai install lite`, `RustShot ai install multilingual`, `RustShot ai remove`.
  - Test `SettingsBarState` bấm chuyển qua lại 3 `AiProfile`, 4 `BgEnginePref`, 4 `OcrEnginePref` và lưu đúng vào `AppConfig`.
- [ ] **Step 2: Triển khai tải file streaming HTTPS (`win32/http.rs` & `linux/http.rs`) + `ai_cmd.rs`**
  - Tải theo từng chunk `64 KB` ghi thẳng xuống đĩa (không giữ toàn bộ model 45 MB trên RAM), xác minh SHA-256 bằng `shot_core::ai::sha256_digest` trước khi đổi tên `.part` sang tên chính thức.
- [ ] **Step 3: Mở rộng cửa sổ `RustShot --setting` thành 2 hàng gọn gàng**
  - Hàng 1 giữ nguyên Chế độ chụp, Ngôn ngữ, Thư mục lưu, Phím tắt nhanh.
  - Hàng 2 cấu hình AI: chọn Gói (`Lite` / `Standard` / `Multi`), `BG Engine`, `OCR Engine`, hiển thị chấm trạng thái model (Xanh = Đã cài, Xám = Chưa cài) và nút tải nhanh.
- [ ] **Step 4: Kiểm tra toàn bộ test & KPI Gate**
  - Run: `cargo test --workspace`, `cargo check-linux`, `.\scripts\build.ps1 -SkipTests`
  - Kỳ vọng: Toàn bộ test pass, `RustShot.exe` `< 450 KB`.

---

### Task 6: Kiểm thử Tích hợp Đầu-Cuối, Cập nhật Tài liệu & Chốt KPI Gate

**Files:**
- Modify: `README.md`, `scripts/install-deps-linux.sh`

- [ ] **Step 1: Kiểm tra thực tế 4 kịch bản cốt lõi**
  1. **Máy sạch chưa có `models/`:** Nút Tách nền tự chạy Thuật toán V2 mượt; nút OCR trên Windows chạy dự phòng `Windows.Media.Ocr`, trên Linux báo hướng dẫn `RustShot ai install`.
  2. **Cài gói `lite` / `standard` / `multilingual`:** `RustShot ai install` tải đúng thư viện + model, kiểm tra SHA-256 thành công, `RustShot ai status` hiển thị đầy đủ.
  3. **AI Tách nền:** Tách ảnh người/vật thể nền phức tạp ra **PNG trong suốt** & **Nền trắng**, giữ `Shift` ép sang V2 tức thì.
  4. **AI OCR:** Bấm thường copy chuẩn Tiếng Việt có dấu / tiếng Anh / CJK vào Clipboard và thoát ngay (`0 MB` RAM); giữ `Shift` mở cửa sổ xem/sửa và lưu `.txt`.
- [ ] **Step 2: Cập nhật `README.md` & `graphify update .`**
  - Bổ sung hướng dẫn sử dụng AI Tách nền, Quét OCR, bảng lệnh `RustShot ai`, cấu hình `[AI]` trong `rustshot.ini`, và cập nhật chỉ số dung lượng `release-min` thực tế.
- [ ] **Step 3: Chạy cổng kiểm định KPI cuối cùng**
  - Run: `.\scripts\build.ps1` và `cargo check-linux`
  - Kỳ vọng: **0 lỗi, 0 cảnh báo, 0 crate cấm, `RustShot.exe` `< 450 KB`**.

