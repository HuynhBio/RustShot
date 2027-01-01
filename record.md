# RUSTSHOT — HƯỚNG DẪN & ĐẶC TẢ PHÁT TRIỂN TÍNH NĂNG QUAY MÀN HÌNH (ANTIGRAVITY SPEC)

> **Mục tiêu:** Bổ sung tính năng quay màn hình vùng chọn (xuất **MP4** bằng tăng tốc phần cứng GPU và **GIF** nội bộ) vào **RustShot** mà vẫn giữ vững triết lý siêu nhẹ, không biến phần mềm thành một bộ công cụ cồng kềnh.
>
> **Nguyên tắc sống còn:** Tuyệt đối **không nhúng bộ mã hóa video (codec) vào binary**. Tận dụng 100% API phần cứng có sẵn của hệ điều hành cho MP4 và tự viết bộ nén GIF tối giản trong `shot-core`.

---

## 1. CHỈ TIÊU KỸ THUẬT BẮT BUỘC (HARD KPIs)

| Chỉ số | Ngưỡng bắt buộc (KPI) | Ghi chú |
| :--- | :--- | :--- |
| **Dung lượng binary tăng thêm** | **< 120 KB** | Tổng file `shot-app.exe` sau khi thêm quay màn hình vẫn **< 250 KB** |
| **Idle RAM (khi không quay)** | **0 MB** | Giữ nguyên kiến trúc On-Demand |
| **CPU khi quay 1080p @ 60fps** | **< 5%** | GPU đảm nhận toàn bộ bước crop, đổi hệ màu và nén H.264 |
| **RAM khi đang quay 1080p** | **< 45 MB** | Không lưu khung hình thô vào RAM, đẩy thẳng vào encoder |
| **Độ trễ bắt đầu quay** | **< 100 ms** | Từ lúc bấm nút Record đến khi bắt đầu ghi khung hình đầu tiên |

---

## 2. QUY TẮC CẤM (ZERO-BLOAT GUARDRAILS)

1. **CẤM TUYỆT ĐỐI các crate mã hóa/xử lý video nặng:**
   * `ffmpeg-next`, `openh264`, `rav1e`, `x264`, `vpx`, `gif` (crate ngoài), `scrap`, `cpal`, `rodio`, `tokio`.
2. **Thư viện duy nhất được phép:**
   * **Windows:** Mở rộng thêm feature tối thiểu trong `windows-sys` (`Win32_Media_MediaFoundation`, `Win32_Graphics_Direct3D11`, `Win32_Media_Audio` ở Giai đoạn 2).
   * **Linux:** Gọi động (`dlopen`) hoặc tạo tiến trình con pipe dữ liệu sang `ffmpeg` hệ thống cho MP4; dùng chung bộ mã hóa GIF thuần `#![no_std]` trong `shot-core`.
3. **Quản lý tài nguyên chặt chẽ (RAII):**
   * Mọi COM interface (`IMFSinkWriter`, `ID3D11Texture2D`, `IDXGIOutputDuplication`) và file descriptor trên Linux phải được giải phóng sạch sẽ khi bấm Stop hoặc có lỗi bất ngờ để tránh hỏng file `.mp4` (thiếu moov atom).

---

## 3. KIẾN TRÚC PIPELINE THEO NỀN TẢNG

### 3.1. Windows — 100% GPU Zero-Copy Pipeline
```text
DXGI Desktop Duplication (ID3D11Texture2D - BGRA)
        │
        ▼ (Chạy hoàn toàn trên GPU)
D3D11 Video Processor (Crop theo vùng chọn + Convert BGRA -> NV12)
        │
        ▼ (Hardware Encoding: NVENC / QuickSync / AMF)
Windows Media Foundation (IMFSinkWriter -> H.264 + MP4 Muxer)
        │
        ▼
   output.mp4
```
* **Ưu điểm:** Không cần cài đặt bất kỳ phần mềm phụ trợ nào trên Windows 10/11, tốc độ cực nhanh, gần như không tốn CPU.

### 3.2. Linux — Hybrid Pipeline (PipeWire/XShm + FFmpeg Pipe)
```text
Wayland (xdg-desktop-portal + PipeWire) hoặc X11 (XShmGetImage)
        │
        ▼
   Khung hình BGRA vùng chọn
        │
        ├──► [Nếu xuất MP4] Pipe raw frames qua stdin tới `ffmpeg` hệ thống
        │    (tự động dùng VA-API / NVENC nếu có, fallback libx264 ultrafast)
        │
        └──► [Nếu xuất GIF] Nén trực tiếp bằng `shot-core/src/gif.rs` (0 phụ thuộc)
```

### 3.3. Bộ mã hóa GIF nội bộ (`shot-core/src/gif.rs` — `#![no_std]`)
* Tự viết bộ nén **GIF89a** gọn nhẹ (~15 KB mã máy):
  * Giảm màu nhanh bằng bảng màu cố định 256 màu (6×6×6 web-safe + grayscale) hoặc Median-Cut đơn giản.
  * Nén **LZW** thuần số nguyên.
  * Chỉ ghi vùng thay đổi (frame delta) để giảm dung lượng file `.gif` đầu ra.
  * Chạy đồng nhất trên cả Windows và Linux mà không cần bất kỳ thư viện ngoài nào.

---

## 4. CẤU TRÚC MODULE BỔ SUNG

```text
crates/
├── shot-core/src/
│   ├── gif.rs                 # Bộ mã hóa GIF89a + LZW thuần #![no_std]
│   └── rec_ui.rs              # Trạng thái & hàm vẽ Thanh điều khiển quay mini (Timer, Pause, Stop)
├── shot-platform/src/
│   ├── record.rs              # Trait VideoRecorder, RecordConfig, RecordFormat
│   ├── win32/record.rs        # DXGI + D3D11 Video Processor + Media Foundation (IMFSinkWriter)
│   └── linux/record.rs        # XShm / PipeWire capture + FFmpeg stdin pipe
└── shot-app/src/
    └── record.rs              # Điều phối vòng đời quay, tạo cửa sổ viền click-through & thanh mini
```

### Trait lõi (`shot-platform/src/record.rs`)
```rust
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecordFormat {
    Mp4,
    Gif,
}

pub struct RecordConfig {
    pub region: Rect,          // Bắt buộc làm tròn chẵn (w & !1, h & !1) cho H.264
    pub fps: u32,              // Mặc định: 30 hoặc 60 (MP4), 15 (GIF)
    pub format: RecordFormat,
    pub output_path: String,
    pub capture_cursor: bool,
}

pub trait VideoRecorder {
    fn start(cfg: &RecordConfig) -> Result<Self, i32> where Self: Sized;
    fn pause(&mut self) -> Result<(), i32>;
    fn resume(&mut self) -> Result<(), i32>;
    /// Kết thúc ghi, đóng gói header MP4/GIF hoàn chỉnh và giải phóng tài nguyên
    fn stop(self) -> Result<(), i32>;
}
```

---

## 5. THIẾT KẾ GIAO DIỆN KHI QUAY (MINIMAL RECORDING UX)

Giữ nguyên ngôn ngữ thiết kế tối giản của **RustShot**:

1. **Kích hoạt từ Thanh công cụ Overlay:**
   * Thêm 1 nút **Record** (icon vòng tròn đỏ `#EF4444` bên trong viền trắng mảnh) ngay cạnh nhóm nút hành động trên thanh công cụ chọn vùng.
   * Click chuột trái để quay **MP4** (hoặc chuột phải / toggle nhỏ để chọn **GIF**).
2. **Khung viền Click-Through (Trong suốt với chuột):**
   * Khi bắt đầu quay, ẩn lớp làm tối nền và thanh công cụ vẽ.
   * Hiển thị **1 khung viền mảnh `2px` màu đỏ cam (`#EA580C`) nằm sát bên ngoài** vùng quay (`region` mở rộng ra ngoài 2px để không bị lọt vào video).
   * Bật cờ xuyên chuột (`WS_EX_TRANSPARENT | WS_EX_LAYERED` trên Windows; vùng input rỗng trên Wayland/X11) để người dùng thao tác bình thường bên trong vùng đang quay.
3. **Thanh điều khiển nổi Mini (Floating Mini Control Bar):**
   * Đặt gọn ngay phía dưới (hoặc trên) khung viền, chiều cao `34px`, bo góc `8px`, nền `#181A1F`, viền `#32363F`:
     * Chấm đỏ nhấp nháy + đồng hồ đếm thời gian (`00:12`).
     * Nút **Pause / Resume** (`16×16`).
     * Nút **Stop** (hình vuông đỏ `#EF4444`, bấm hoặc nhấn `Esc` / phím tắt toàn cục để dừng và lưu ngay).

---

## 6. LỘ TRÌNH TRIỂN KHAI 2 GIAI ĐOẠN (PHASES)

### Giai đoạn 1 (Ưu tiên cao — Quay Video không tiếng + GIF)
* **Nhiệm vụ:**
  1. Bổ sung cờ CLI: `shot-app record --fps 60 --format mp4 -p out.mp4` (hỗ trợ test nhanh không cần UI).
  2. Triển khai `shot-core/src/gif.rs` (mã hóa GIF89a nội bộ) kèm unit test kiểm tra header và khung hình.
  3. **Windows (`win32/record.rs`):** Triển khai pipeline `DXGI → D3D11 Video Processor (NV12) → IMFSinkWriter (H.264 MP4)`. Lưu ý ép kích thước `width` và `height` chia hết cho 2.
  4. **Linux (`linux/record.rs`):** Triển khai thu khung hình qua `XShm` (X11) / `PipeWire` (Wayland) và đẩy vào `ffmpeg` pipe cho MP4 hoặc `gif.rs` cho GIF.
  5. Tích hợp nút Record vào Overlay Toolbar, dựng khung viền **Click-Through** và **Mini Control Bar**.
* **Cổng kiểm duyệt (Gate 1):**
  * [ ] Quay được vùng chọn 1080p @ 60fps ra `.mp4` phát mượt trên Windows Media Player / VLC.
  * [ ] Quay được vùng chọn ra `.gif` không cần cài đặt thêm công cụ ngoài.
  * [ ] Chuột thao tác xuyên qua khung viền bình thường, khung viền không bị dính vào video đầu ra.
  * [ ] Dung lượng binary `release-min` tăng **< 120 KB**; CPU khi quay MP4 **< 5%**.

### Giai đoạn 2 (Mở rộng — Âm thanh & Hiệu ứng)
* **Nhiệm vụ:**
  1. Thêm tùy chọn thu âm thanh hệ thống (**WASAPI Loopback** trên Windows / **PipeWire** trên Linux) và Micro, trộn vào luồng AAC của `IMFSinkWriter` / `ffmpeg`.
  2. Đồng bộ timestamp (PTS) giữa luồng Video và Audio dựa trên đồng hồ đơn điệu (`QueryPerformanceCounter` / `CLOCK_MONOTONIC`).
  3. Tùy chọn vẽ vòng tròn lan tỏa khi click chuột (Mouse Click Highlight).
* **Cổng kiểm duyệt (Gate 2):**
  * [ ] Video dài 5 phút không bị lệch tiếng (A/V drift < 30ms).
  * [ ] Không memory leak khi bấm Pause/Resume nhiều lần.