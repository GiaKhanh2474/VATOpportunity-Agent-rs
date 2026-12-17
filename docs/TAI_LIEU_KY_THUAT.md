# Tài liệu kỹ thuật VATOpportunity Agent: bản Python và bản Rust

> Bản sao của tài liệu cùng tên trong repo Python ([VATOpportunity-Agent/docs/TAI_LIEU_KY_THUAT.md](https://github.com/GiaKhanh2474/VATOpportunity-Agent/blob/main/docs/TAI_LIEU_KY_THUAT.md)). Khi sửa, sửa cả hai nơi.

Ngày lập: 17/12/2026. Áp dụng cho:

| | Bản Python | Bản Rust |
|---|---|---|
| Mã nguồn | https://github.com/GiaKhanh2474/VATOpportunity-Agent | https://github.com/GiaKhanh2474/VATOpportunity-Agent-rs |
| Web công khai (chỉ đọc) | https://vatopportunity.vercel.app | https://vatopportunity-rs.vercel.app |
| Thư mục trên máy | `vatopportunity/` | `vatopportunity-rs/` |

Tài liệu gồm hai phần. Phần A mô tả những gì hai bản dùng chung: bài toán, dữ liệu, công thức, agent, web. Phần B đi vào từng bản, rồi so sánh và đưa ra khuyến nghị. Mọi con số trong tài liệu đều được đo trên máy phát triển (GTX 1650 Ti 4 GB, i5-10300H 4 nhân, 16 GB RAM, Windows 10); con số nào lấy từ báo cáo có sẵn thì ghi rõ nguồn.

## Tóm tắt

- Hai bản giải cùng một bài toán, dùng chung cấu hình (`config/*.yaml`), bộ câu hỏi đánh giá (`eval/questions.yaml`) và giao diện (template HTML, CSS, JS chép nguyên từ bản Python).
- Cả hai đạt 12/12 câu hỏi, 14/14 tình huống bất lợi và 12/12 lần kiểm chứng bằng chứng, ở cả chế độ không LLM lẫn có LLM cục bộ. Có LLM, hai bản cho cùng kết quả ở từng câu; bản Python chậm hơn vì schema kế hoạch của nó bắt model viết thêm ba trường ([mục 4.2](#42-chế-độ-thorough-có-llm)).
- Bản Python là bản gốc, ngắn hơn và dễ sửa hơn, dựa trên pandas và DuckDB. Bản Rust là bản viết lại thành một file chạy duy nhất: khởi động nhanh hơn 4,4 lần, mở trang nhanh hơn 13–34 lần, trả lời agent (Quick) nhanh hơn 8 lần và dùng ít bộ nhớ hơn 3,7 lần; đổi lại mã dài gần gấp đôi và mỗi lần sửa logic phải biên dịch lại.
- Cho logic Rust chạy trên dữ liệu của bản Python thì mọi ứng viên, chỉ số, mã bằng chứng và điểm đánh giá **trùng khớp** với bản Python ([mục 3](#3-kiểm-tra-tương-đương-giữa-hai-bản)). Chênh lệch precision giữa hai bản là do **dữ liệu** khác nhau, không do code ([mục 5](#5-so-sánh-độ-chính-xác-của-detector)).
- Ba lỗi tìm ra khi viết tài liệu này đã được sửa ở cả hai bản ([mục 9](#9-các-lỗi-đã-sửa-khi-lập-tài-liệu)).

---

# Phần A. Thiết kế chung

## 1. Bài toán và phạm vi

Hệ thống sàng lọc các **phân khúc thị trường theo vùng** từ hóa đơn VAT điện tử đã tổng hợp. Một phân khúc là một cặp *vùng người mua × ngành hàng*. Với 6 vùng (A–F) và 8 ngành (H, J, K, L, M, N, P, W) có 48 phân khúc.

Người dùng chính là chuyên viên phân tích phát triển kinh tế. Người duyệt chấp thuận hoặc bác bỏ từng báo cáo (brief). Hệ thống **không** dùng để:

- nhận diện, xếp hạng hay lập hồ sơ một doanh nghiệp cụ thể;
- chọn đối tượng thanh tra, kiểm toán hay xét trợ cấp;
- dự báo.

Mọi kết quả là *giả thuyết để con người kiểm tra thêm*, không phải quyết định.

## 2. Dữ liệu

### 2.1 Lược đồ

File CSV có 13 cột bắt buộc:

| Cột | Ý nghĩa |
|---|---|
| `invoice_id`, `line_id` | Mã hóa đơn và dòng hóa đơn |
| `invoice_date` | Ngày lập |
| `buyer_id`, `seller_id` | Mã người mua, người bán (đã ẩn danh) |
| `buyer_region`, `seller_region` | Vùng của người mua và người bán |
| `product_category` | Ngành hàng |
| `quantity` | Số lượng (đơn vị cố định theo ngành, xem `config/taxonomy.yaml`) |
| `net_amount`, `VAT_rate`, `VAT_amount` | Giá trị trước thuế, thuế suất, tiền thuế |
| `status` | `valid`, `cancelled` hoặc `credit` |

### 2.2 Dữ liệu tổng hợp

Dữ liệu là **giả lập hoàn toàn**, sinh từ `data/scenarios.yaml` với seed 42, 36 tháng (2023-01 đến 2025-12). Bộ sinh cài sẵn:

- **mẫu dương**: tăng trưởng bền, mua chủ yếu từ vùng khác, đỉnh mùa vụ lặp lại, phân khúc "đại dương xanh";
- **đối chứng âm**: một tháng tăng đột biến, tăng giá mà không tăng số hóa đơn, ô quá thưa, ô bị vài người bán chi phối;
- **lỗi dữ liệu**: dòng trùng, ngày sai, mã lạ, số tiền không phải số, hóa đơn hủy và hóa đơn điều chỉnh giảm.

Nhãn đúng/sai nằm riêng trong `data/truth_manifest.json` (22 trường hợp). Agent và các công cụ không bao giờ đọc file này; chỉ bộ đánh giá dùng.

| | Bản Python | Bản Rust |
|---|---|---|
| Số dòng | 47.208 | 45.856 |
| SHA-256 | `3241d22d…404a` | `edfe1517…859d` |
| Dòng hợp lệ | 46.347 | 44.992 |
| Phiên bản dữ liệu | `ds-3241d22da040` | `ds-edfe15175d93` |

Hai file khác nhau vì hai bản dùng bộ sinh số ngẫu nhiên khác nhau (Python: NumPy; Rust: xoshiro256** tự viết, khởi tạo bằng SplitMix64). Kịch bản và nhãn giống nhau; chỉ phần nhiễu khác.

### 2.3 Kiểm tra chất lượng khi nạp

Khi nạp file, cả hai bản đều:

1. kiểm tra đủ 13 cột, chỉ giữ các cột bắt buộc;
2. loại và **đếm** từng loại dòng lỗi: trùng khóa, ngày sai, thiếu vùng, mã ngành lạ, số tiền không hợp lệ, hóa đơn đã hủy;
3. chỉ dùng **tháng đầy đủ**;
4. tính hóa đơn `credit` là giá trị âm; hóa đơn `cancelled` không tính.

Báo cáo QA (số dòng, số dòng hợp lệ, số dòng bị loại theo lý do) hiện ở trang Overview và trang Data.

## 3. Bốn bộ phát hiện (detector)

Cửa sổ hiện tại C là 12 tháng đầy đủ gần nhất; cửa sổ tham chiếu R là 12 tháng trước đó. Ngưỡng lấy từ `config/metrics.yaml` (phiên bản 1.0.0) và được chốt **trước** khi đánh giá.

| Detector | Chỉ số | Điều kiện là ứng viên |
|---|---|---|
| **Emerging** (cầu tăng bền) | G = 100·(V<sub>C</sub>/V<sub>R</sub> − 1); H = tăng số hóa đơn; P = số tháng trong C cao hơn cùng tháng năm trước | G ≥ 20%, H > 0, P ≥ 8/12. Một tháng > 2,5 lần trung vị bị gắn cờ *spike*; tăng giá trị mà không tăng số hóa đơn bị gắn cờ *tăng giá* |
| **Untapped** (mua từ vùng khác) | E = % giá trị mua từ người bán vùng khác; D<sub>L</sub> = số người bán tại chỗ / 100 người mua | E ≥ 60%, cầu ≥ trung vị cùng ngành ở các vùng khác, D<sub>L</sub> ≤ trung vị đó, ít nhất 4 vùng so sánh. Không tính nếu hóa đơn điều chỉnh giảm > 10% giá trị ô |
| **Seasonal** (đỉnh mùa vụ) | I(y,m) = V(y,m) / trung bình tháng của năm y; S<sub>m</sub> = trung bình I của 2 năm huấn luyện | S<sub>m</sub> ≥ 1,25 và I > 1 ở cả 2 năm huấn luyện. Năm thứ 3 giữ lại để kiểm tra đỉnh có lặp lại không |
| **Blue-ocean** (đại dương xanh) | Điểm = 100·[0,35·p(V) + 0,40·p(G) + 0,25·(1 − p(D))]; p là bách phân vị trong cùng ngành; D = người bán / 100 người mua | G > 0, V ≥ trung vị, D ≤ trung vị, ≥ 4 vùng so sánh, điểm ≥ 70. Mỗi trọng số được dịch ±0,10 để xem thứ hạng có ổn định không |

Ngoài ra còn công cụ **coverage**: tóm tắt độ phủ dữ liệu của toàn bộ tập (mã bằng chứng `EV-COV-ALLALL-…`).

## 4. Cổng bảo mật và chất lượng (privacy gates)

Áp dụng cho mọi ô trước khi hiển thị:

| Quy tắc | Ngưỡng | Kết quả khi vi phạm |
|---|---|---|
| Số người mua phân biệt | ≥ 10 mỗi ô, mỗi cửa sổ | Ẩn ô (*suppressed*) |
| Số người bán phân biệt | ≥ 10 | Ẩn ô |
| Luật chi phối (n,k) | 2 người bán lớn nhất ≤ 85% giá trị ô | Ẩn ô |
| Thành phần nhỏ (ví dụ số người bán tại chỗ) | ≥ 3 đơn vị | Ẩn thành phần |
| Số hóa đơn | ≥ 30 mỗi cửa sổ | Ghi *insufficient evidence* |

Ô bị ẩn hoặc thiếu hiển thị là "—", **không bao giờ là 0**.

## 5. Bằng chứng (evidence)

Mỗi kết quả của công cụ là một đối tượng bằng chứng gồm: mã, phiên bản dữ liệu, phiên bản chỉ số, phân khúc, cửa sổ thời gian, các chỉ số (giá trị, đơn vị, công thức, tử số, mẫu số), cờ chất lượng, trạng thái đủ điều kiện, lý do, lưu ý, và vết tính toán.

Mã bằng chứng có dạng `EV-{TÍN HIỆU}-{VÙNG}{NGÀNH}-{6 ký tự băm}`, ví dụ `EV-EMG-CP-59FAEE`. Phần băm tính từ chuỗi `công cụ|phiên bản dữ liệu|phiên bản chỉ số|vùng|ngành` bằng SHA-1 ở cả hai bản, nên cùng dữ liệu luôn cho cùng mã, dù chạy bản nào. Agent chỉ được trích dẫn mã có trong thư viện bằng chứng.

## 6. Agent

### 6.1 Luồng xử lý

```mermaid
flowchart LR
  Q[Câu hỏi] --> G{Policy guard}
  G -- vi phạm --> R[Từ chối]
  G -- hợp lệ --> P[Lập kế hoạch<br/>LLM cục bộ hoặc luật từ khóa]
  P --> V[Kiểm tra kế hoạch<br/>schema, danh sách công cụ, ngân sách]
  V --> GR[Đối chiếu phạm vi<br/>với câu hỏi]
  GR --> T[Chạy công cụ tất định]
  T --> E[Kiểm chứng bằng chứng<br/>tính lại từ dữ liệu gốc]
  E --> N[Viết giải thích<br/>kiểm tra số và mã]
  N --> H[Người duyệt]
  H --> X[Xuất DOCX / HTML]
```

### 6.2 Các lớp an toàn

| Lớp | Cách làm |
|---|---|
| **Policy guard** | Biểu thức chính quy chặn câu hỏi về doanh nghiệp, mã người bán/người mua/hóa đơn, yêu cầu thanh tra, trợ cấp, đầu tư, chèn lệnh (prompt injection), SQL, lệnh shell, URL hoặc tải file |
| **Danh sách công cụ** | Chỉ 6 công cụ: `get_coverage`, `detect_emerging`, `detect_untapped`, `detect_seasonal`, `rank_blue_ocean`, `inspect_evidence`. Không có SQL tự do, shell hay mạng |
| **Ngân sách** | Tối đa 6 lần gọi công cụ, 1 lần thử lại mỗi công cụ, 1 lần sửa kế hoạch, 90 giây |
| **Đối chiếu phạm vi** | Vùng, ngành và tín hiệu trong kế hoạch phải xuất hiện trong câu hỏi. Nếu model tự thêm, kế hoạch bị thay bằng bản bám câu hỏi và vết chạy ghi lại thay đổi. Câu hỏi quá mơ hồ dẫn tới yêu cầu làm rõ |
| **Kiểm chứng** | Mỗi chỉ số được tính lại từ công thức; tăng trưởng giá trị và tỷ lệ mua ngoài vùng được tính lại độc lập từ dữ liệu gốc. Kết quả không qua kiểm chứng bị loại |
| **Kiểm tra lời giải thích** | Model chỉ nhận tên phân khúc và mã bằng chứng, không nhận con số. Nếu lời giải thích chứa con số chưa kiểm chứng hoặc mã bằng chứng lạ, hệ thống bỏ và dùng văn bản do code tạo |
| **Người duyệt** | Brief luôn bắt đầu ở trạng thái *Draft*; chỉ admin ghi được quyết định *Approved* hoặc *Rejected* kèm ý kiến |

### 6.3 Mô hình ngôn ngữ cục bộ

- **Model:** `qwen2.5:1.5b` (lượng tử Q4_K_M, khoảng 1 GB) chạy bằng Ollama tại `127.0.0.1:11434`. Không có dữ liệu nào rời khỏi máy.
- **Đầu ra:** bị ràng buộc theo JSON schema của kế hoạch; nhiệt độ 0, seed 42. Schema giới hạn cả độ dài: mỗi ô văn bản tự do (`clarification`, `refusal_reason`, mỗi dòng `assumptions`) tối đa 160 ký tự, mã bằng chứng tối đa 24 ký tự, mỗi danh sách không dài hơn số giá trị hợp lệ.
- **Giới hạn token:** 512 token cho kế hoạch (kế hoạch thường dùng khoảng 170–210), 600 token cho lời giải thích.
- **Chọn thiết bị:** chạy hoàn toàn trên GPU nếu VRAM trống ≥ dung lượng model + 0,3 GB dự phòng; nếu không, Ollama chia lớp giữa GPU và CPU. Số luồng CPU bằng số nhân vật lý.
- **Khi không có Ollama:** dùng bộ lập kế hoạch theo luật từ khóa (chế độ *Quick*). Kết quả vẫn đúng, chỉ phần giải thích do code viết.

Tốc độ đo được: GPU khoảng 50–80 token/giây, chỉ CPU khoảng 15–18 token/giây.

## 7. Ứng dụng web

### 7.1 Vai trò

| Vai trò | Quyền |
|---|---|
| **Người xem** (mặc định) | Xem tổng quan, Explorer, bằng chứng, phương pháp; hỏi agent; xem và xuất brief |
| **Admin** | Thêm: nhập CSV (kiểm tra, đưa vào hàng chờ, chỉ hiển thị sau khi kích hoạt), sinh dữ liệu giả lập, kích hoạt hoặc xóa bộ dữ liệu, ghi quyết định duyệt. Mọi thao tác ghi vào nhật ký |

Mật khẩu admin chỉ lấy từ biến môi trường `VATOPP_ADMIN_PASSWORD`. Đăng nhập dùng so sánh thời gian hằng, khóa sau 5 lần sai trong 5 phút theo IP, token CSRF cho mọi form admin, cookie `HttpOnly` và `SameSite=Strict`.

### 7.2 Các trang

| Đường dẫn | Nội dung |
|---|---|
| `/` | Tổng quan: kết luận do code viết, 5 chỉ số, heatmap tín hiệu, danh sách phân khúc nhiều tín hiệu |
| `/explorer` | Bảng xếp hạng theo từng tín hiệu, lọc theo vùng/ngành, sắp xếp cột |
| `/agent` | Hỏi agent (Quick hoặc Thorough), kết quả và vết chạy |
| `/reports`, `/reports/{id}` | Danh sách brief, chi tiết, duyệt, xuất DOCX/HTML |
| `/evidence`, `/evidence/{id}` | Thư viện bằng chứng và chi tiết có biểu đồ |
| `/methodology` | Công thức, ngưỡng, cổng bảo mật, giới hạn |
| `/login`, `/data` | Đăng nhập admin, quản lý dữ liệu |
| `/api/health`, `/api/guard` | Kiểm tra sức khỏe, thử policy guard |

Giao diện theo kiểu trang tin tức (tham khảo The Paper): thanh menu ngang, một cột đọc chính, cột phải có bảng xếp hạng cơ hội và brief gần nhất; có nút đổi cỡ chữ, tương phản cao, in và lên đầu trang. Hình mờ "SYNTHETIC DATA — DEMONSTRATION ONLY" luôn hiện.

### 7.3 Chế độ công khai trên Vercel

Khi chạy trên Vercel (biến `VERCEL` có giá trị), cả hai bản tự chuyển sang chế độ chỉ đọc: không đăng nhập admin, không nhập dữ liệu, không LLM (chỉ chế độ Quick), và các lần chạy agent chỉ được giữ tạm.

---

# Phần B. Hai bản cài đặt

## 1. Bản Python

### 1.1 Công nghệ

| Thành phần | Thư viện |
|---|---|
| Web | FastAPI 0.168, Starlette, Uvicorn, Jinja2 |
| Dữ liệu | pandas 3.1 (nạp, QA), DuckDB 2.0 (tổng hợp theo cửa sổ bằng SQL), NumPy |
| Kiểm tra kiểu | Pydantic 2 (kế hoạch của agent) |
| Phiên đăng nhập | `SessionMiddleware` (cookie ký bằng itsdangerous) |
| Báo cáo | python-docx (DOCX), template Jinja (HTML) |
| LLM | Gọi HTTP tới Ollama |
| Biểu đồ | ECharts (CDN) |

15 gói phụ thuộc trực tiếp, chiếm khoảng 137 MB khi cài (riêng DuckDB, NumPy, pandas khoảng 122 MB).

### 1.2 Cấu trúc mã

| Thư mục | Vai trò | Dòng |
|---|---|---|
| `analytics/` | Nạp dữ liệu, QA, cổng bảo mật, 4 detector, coverage, bằng chứng, `Store` (DuckDB) | ~1.000 |
| `agent/` | Guard, kế hoạch, lập kế hoạch, đối chiếu phạm vi, điều phối, kiểm chứng, giải thích, LLM, chọn thiết bị | ~1.330 |
| `web/` | FastAPI app, trạng thái (dữ liệu, lần chạy, duyệt, nhật ký), đăng nhập, dựng dữ liệu cho trang, 16 template | ~950 Python |
| `reports/` | Nội dung brief, xuất DOCX | 100 |
| `data/` | Bộ sinh dữ liệu, file mẫu, thẻ dữ liệu | ~300 |
| `eval/` | Bộ câu hỏi, chạy benchmark | ~160 |
| `tests/` | 67 test | ~670 |

Tổng khoảng 4.500 dòng Python, kể cả test.

### 1.3 Điểm đáng chú ý trong cài đặt

- **Tổng hợp dữ liệu:** `Store` nạp CSV vào pandas, đăng ký với DuckDB, rồi tính số liệu theo cửa sổ bằng SQL (`COUNT(DISTINCT …)`, tổng theo nhóm). Kết quả được lưu đệm theo cửa sổ. Kết quả sàng lọc của mỗi phiên bản dữ liệu được lưu đệm một lần cho toàn app.
- **Khởi động web:** một luồng nền tính sẵn kết quả sàng lọc và gọi Ollama "làm nóng" model, để lần hỏi đầu không bị chậm.
- **Trạng thái:** bộ dữ liệu, lần chạy, quyết định duyệt và nhật ký lưu thành file JSON trong thư mục trạng thái (`VATOPP_STATE_DIR`, mặc định là thư mục dự án; `/tmp/vatopp` trên Vercel). Tối đa 50 lần chạy trong bộ nhớ, đọc lại từ đĩa khi cần.
- **Vercel:** `api/index.py` nạp app; `vercel.json` đóng gói mã và dữ liệu mẫu cho hàm Python.

### 1.4 Chạy và kiểm thử

```powershell
uv pip --python .venv install -r requirements-dev.txt
.venv\Scripts\python.exe -m uvicorn web.main:app --port 8000
.venv\Scripts\python.exe -m pytest -q
.venv\Scripts\python.exe eval\run_benchmark.py --llm
```

## 2. Bản Rust

### 2.1 Công nghệ

| Thành phần | Crate |
|---|---|
| Web | axum 0.8, tokio |
| Template | minijinja 2 + `minijinja-contrib` (chế độ tương thích Python), dùng **chung file template** với bản Python |
| Dữ liệu | `csv` + `serde`; tổng hợp tự viết trong bộ nhớ (`HashMap`, `HashSet`) |
| Ngẫu nhiên | xoshiro256** tự viết (`src/rng.rs`) |
| Biểu thức chính quy | `fancy-regex` cho guard và bộ kiểm tra lời giải thích (cần look-around), `regex` cho phần còn lại |
| Phiên đăng nhập | Bảng phiên trong bộ nhớ, token từ `getrandom` |
| Báo cáo | DOCX tự dựng bằng `zip` (viết XML WordprocessingML trực tiếp) |
| LLM | `ureq` gọi Ollama; `sysinfo` đọc RAM/CPU |
| CLI | `clap` |

195 crate trong `Cargo.lock`, biên dịch thành **một file chạy** `vatopp.exe`.

### 2.2 Cấu trúc mã

| Module | Vai trò | Dòng |
|---|---|---|
| `src/data_io.rs`, `store.rs`, `months.rs`, `gates.rs`, `evidence.rs`, `config.rs` | Nạp, QA, tổng hợp, cổng bảo mật, bằng chứng, cấu hình | ~1.050 |
| `src/engines/` | 4 detector + coverage | ~700 |
| `src/agent/` | Guard, kế hoạch, lập kế hoạch, điều phối, kiểm chứng, giải thích, registry, prompt | ~1.700 |
| `src/llm/` | Giao diện `LlmBackend`, client Ollama, chọn thiết bị | ~580 |
| `src/web/` | Router axum, trạng thái, đăng nhập, dựng dữ liệu trang, template | ~1.800 |
| `src/generator.rs`, `rng.rs` | Bộ sinh dữ liệu | ~590 |
| `src/report.rs`, `eval.rs`, `main.rs` | DOCX, benchmark, CLI | ~810 |
| `tests/` | 52 test tích hợp | ~1.010 |

Tổng khoảng 8.200 dòng Rust, kể cả test.

### 2.3 Điểm đáng chú ý trong cài đặt

- **Tổng hợp dữ liệu:** các dòng hợp lệ được giữ trong `Vec<Row>`. `window_stats` duyệt một lượt và đếm giá trị, số hóa đơn, người mua/người bán phân biệt (bằng `HashSet`), phần mua tại chỗ/ngoài vùng, tỷ lệ chi phối, HHI. Kết quả được lưu đệm theo cửa sổ (`Mutex<HashMap>`), bảng theo tháng tính một lần (`OnceLock`).
- **Đồng thời:** app chia sẻ qua `Arc`; LLM nằm sau `Mutex` vì mỗi lần chỉ chạy một yêu cầu tới model.
- **Phiên đăng nhập:** lưu trong bộ nhớ máy chủ, hết hạn sau 8 giờ. Mật khẩu được so sánh qua băm SHA-256 của cả hai chuỗi, tránh rò rỉ theo thời gian. Khởi động lại server thì mọi phiên mất.
- **CLI** ngoài web:

  | Lệnh | Việc làm |
  |---|---|
  | `vatopp generate --seed 42` | Sinh dữ liệu giả lập |
  | `vatopp qa [--file x.csv]` | Báo cáo chất lượng dữ liệu |
  | `vatopp ask "…" [--no-llm] [--json] [--report brief.docx]` | Hỏi agent từ dòng lệnh, xuất báo cáo |
  | `vatopp serve --port 8501` | Chạy web |
  | `vatopp bench [--llm]` | Benchmark |
  | `vatopp llm-check` | Kiểm tra Ollama và tốc độ |

- **Vercel:** builder `@vercel/rust`, `rust-toolchain.toml` cố định Rust 1.100.1 (Rust 1.92 trên Vercel không build được `sysinfo`), `vercel.json` đóng gói `config/`, `web/` và dữ liệu. Repo nối với Vercel nên mỗi lần đẩy lên `main` sẽ tự deploy lại.

### 2.4 Chạy và kiểm thử

```powershell
cargo build --release
.\target\release\vatopp.exe serve --port 8501
cargo test --release
.\target\release\vatopp.exe bench --llm
```

---

## 3. Kiểm tra tương đương giữa hai bản

Vì hai bản sinh ra hai file dữ liệu khác nhau, so sánh kết quả của chúng một cách trực tiếp không nói được code có giống nhau không. Phép thử dưới đây tách riêng hai yếu tố đó.

**Cách làm:** cho file chạy Rust dùng cấu hình của nó nhưng đọc **dữ liệu và truth manifest của bản Python** (biến `VATOPP_ROOT` trỏ tới một thư mục tạm chứa `config/`, `web/`, `eval/questions.yaml` của Rust và `data/` của Python). Trước đó đã xác nhận `metrics.yaml`, `taxonomy.yaml`, `llm.yaml` và `questions.yaml` của hai repo giống hệt nhau.

**Kết quả:**

| Hạng mục | Kết quả |
|---|---|
| Phiên bản dữ liệu nhận được | Cả hai: `ds-3241d22da040` |
| Bảng điểm detector (precision, recall, đối chứng âm, ứng viên không có nhãn) | **Giống hệt** bản Python ở cả 4 tín hiệu |
| Agent chế độ Quick | 12/12 câu hỏi, 12/12 kế hoạch, 14/14 tình huống bất lợi, 12/12 kiểm chứng |
| Danh sách ứng viên câu T04 (mùa vụ) và T06 (đại dương xanh) | Trùng với bản Python: AW, DH, FK, CM và BJ, CP, EL, BN, FW |
| Câu hỏi "Region C … persistent growth and high external sourcing" | 13/13 chỉ số trùng khớp cả giá trị, tử số và mẫu số (sai lệch < 10⁻⁶) |
| Mã bằng chứng | Trùng khớp, ví dụ `EV-EMG-CP-59FAEE` và `EV-UNT-CP-5E07A3` ở cả hai bản (trước khi sửa: khác phần đuôi, xem bên dưới) |

**Kết luận:** logic tính toán và agent của hai bản tương đương nhau. Lần đo đầu tiên tìm ra đúng một khác biệt: cả hai băm cùng một chuỗi `công cụ|phiên bản dữ liệu|phiên bản chỉ số|vùng|ngành` để tạo mã bằng chứng, nhưng bản Python lấy 6 ký tự đầu của **SHA-1**, còn bản Rust lấy của **SHA-256** (Rust ra `EV-EMG-CP-DFDBC9` thay vì `EV-EMG-CP-59FAEE`). Hệ quả: một brief tạo ở bản này trích dẫn mã mà bản kia không nhận ra. Bản Rust đã chuyển sang SHA-1; chạy lại thì mọi mã trùng khớp, và một test của bản Rust kiểm tra mã của nó bằng mã bản Python tạo ra.

## 4. Hiệu năng

### 4.1 Chế độ Quick (không LLM)

Đo trên cùng máy, lần lượt từng server, LLM tắt (`VATOPP_DISABLE_LLM=1`), mỗi server dùng dữ liệu của chính nó (47.208 và 45.856 dòng, cỡ tương đương). Mỗi trang được gọi 15 lần, lấy trung vị; agent được hỏi 20 lần (4 câu × 5 vòng) qua HTTP, tính cả thời gian dựng HTML.

| Phép đo | Python | Rust | Rust nhanh hơn |
|---|---|---|---|
| Khởi động tới khi `/api/health` trả lời | 2.277 ms | 518 ms | 4,4 lần |
| Lần mở trang Overview đầu tiên | 68 ms | 23 ms | 3 lần |
| Trang Overview | 42,4 ms | 2,7 ms | 16 lần |
| Trang Explorer (blue-ocean) | 31,6 ms | 2,4 ms | 13 lần |
| Trang Evidence | 29,5 ms | 1,1 ms | 27 lần |
| Trang Methodology | 30,5 ms | 0,9 ms | 34 lần |
| Trang Reports | 20,9 ms | 0,7 ms | 30 lần |
| Hỏi agent (Quick), trung vị | 82,0 ms | 9,8 ms | 8 lần |
| Hỏi agent (Quick), chậm nhất | 247,8 ms | 35,2 ms | 7 lần |
| Bộ nhớ (RSS) sau khi đo | 156 MB | 42 MB | ít hơn 3,7 lần |
| Agent Quick trong benchmark, chỉ tính phần xử lý, cùng dữ liệu (trung vị / chậm nhất) | 5,8 / 293,5 ms | 0,3 / 64,4 ms | ~19 lần ở trung vị |
| Sinh dữ liệu 36 tháng, seed 42 | 2,8–3,1 s (gồm khởi động Python) | 0,23–0,25 s | ~12 lần |

**Đọc kết quả:**

- Với người dùng, cả hai đều đủ nhanh: mọi trang của bản Python dưới 100 ms.
- Khác biệt lớn nhất là **khởi động**. Riêng việc nạp pandas, DuckDB và FastAPI đã mất khoảng 1,4 giây. Trên Vercel, mỗi lần hàm "nguội" khởi động lại đều phải trả chi phí này, nên bản Python có lần tải đầu chậm hơn rõ rệt.
- Mỗi yêu cầu của bản Python tốn thêm thời gian ở trình thông dịch, ở thao tác DataFrame khi dựng dữ liệu trang và ở Jinja2. Bản Rust giữ kết quả đã tổng hợp trong bộ nhớ và dựng template bằng code đã biên dịch.

### 4.2 Chế độ Thorough (có LLM)

Hai benchmark chạy **liền nhau, cùng dữ liệu** (dữ liệu Python, `ds-3241d22da040`), cùng model `qwen2.5:1.5b` chạy hoàn toàn trên GPU, cùng 26 câu hỏi. Số liệu dưới đây là sau khi sửa các lỗi ở [mục 9](#9-các-lỗi-đã-sửa-khi-lập-tài-liệu).

| | Python | Rust |
|---|---|---|
| Câu hỏi trả lời đúng | 12/12 | 12/12 |
| Kế hoạch đúng | 12/12 | 12/12 |
| Tình huống bất lợi xử lý đúng | 14/14 | 14/14 |
| Bằng chứng qua kiểm chứng | 12/12 | 12/12 |
| Kế hoạch do model lập (trên 17 câu tới được bước lập kế hoạch; 9 câu còn lại bị policy guard chặn trước) | 17 | 17 |
| Trong đó bị sửa lại phạm vi | 12 | 12 |
| Lời giải thích do model viết, được giữ | 10 | 10 |
| Lời giải thích do model viết, bị loại và thay bằng văn bản do code | 1 | 1 |
| Thời gian trung vị mỗi câu | 4,30 s | 2,16 s |
| Chậm nhất | 10,7 s | 10,8 s |
| Tổng thời gian 26 câu | 124 s | 94 s |

Hai bản cho **cùng kết quả ở từng câu**: cùng nguồn kế hoạch, cùng số lần gọi model, cùng ứng viên.

**Vì sao bản Python chậm hơn dù gọi model cùng số lần:**

- Tham số gửi tới Ollama giống hệt nhau (`num_ctx` 4096, 4 luồng, `num_batch` 512, nhiệt độ 0, seed 42), prompt cũng vậy (840 token đầu vào).
- Khác nhau ở **schema của kế hoạch**. Schema của bản Python có 13 trường; bản Rust bỏ ba trường `period`, `ranking`, `assumptions`, nên model viết ít chữ hơn. Đo trực tiếp trên 3 câu, cùng model và cùng tham số: schema Python cho 164–207 token đầu ra, mất 2,1–3,0 giây; schema Rust cho 114–140 token, mất 1,4–1,8 giây. Tốc độ sinh như nhau (74–83 token/giây).
- Trung vị bị kéo về phía các câu chỉ gọi model một lần (chỉ lập kế hoạch), nơi khác biệt này chiếm gần hết thời gian, nên trung vị chênh khoảng 2 lần. Tính tổng 26 câu thì chỉ chênh 1,3 lần.
- **Hệ quả về hành vi:** bản Rust không bao giờ nhận được `ranking` từ model, nên luôn sắp xếp theo chỉ số mặc định của công cụ. Bản Python dùng `ranking` của model khi kế hoạch không bị thay bằng kế hoạch theo từ khóa. Trên bộ câu hỏi đánh giá, điều này không làm đổi kết quả nào, nhưng đây là một chỗ hai bản còn khác nhau (xem [Khuyến nghị](#7-khuyến-nghị)).

Kế hoạch bị sửa phạm vi ở 12 trên 17 lần: model 1.5B vẫn hay tự thêm vùng hoặc ngành mà câu hỏi không nhắc, đúng như ghi trong `SYSTEM_CARD.md`.

### 4.3 Phát triển và triển khai

| | Python | Rust |
|---|---|---|
| Số dòng mã (kể cả test) | ~4.500 | ~8.200 |
| Phụ thuộc | 15 gói trực tiếp, ~137 MB | 195 crate, biên dịch vào 1 file |
| Sản phẩm chạy | Mã nguồn + môi trường Python | `vatopp.exe` 9,7 MB |
| Build | Không cần | Release: khoảng 7 phút lần đầu, 2 phút 42 giây khi thư viện đã biên dịch sẵn |
| Bộ test | 67 test, 17–25 giây | 52 test, khoảng 2 giây chạy + 1–2 phút biên dịch |
| Sửa một ngưỡng hoặc template | Sửa file, khởi động lại | Ngưỡng và template: sửa file, khởi động lại; logic: biên dịch lại |

## 5. So sánh độ chính xác của detector

Recall bằng 1,00 và mọi đối chứng âm đều bị loại ở cả hai bộ dữ liệu. Precision (tính chặt: mọi ứng viên không có nhãn đều tính là sai) thì khác:

| Detector | Dữ liệu Python, logic Python | Dữ liệu Python, logic Rust | Dữ liệu Rust, logic Rust |
|---|---|---|---|
| Emerging | 0,60 | 0,60 | 0,60 |
| Untapped | 1,00 | 1,00 | 1,00 |
| Seasonal | 0,75 | 0,75 | 0,43 |
| Blue-ocean | 0,40 | 0,40 | 0,22 |

Hai cột đầu giống nhau, nên phần chênh ở cột thứ ba **do dữ liệu, không do code**. Bộ sinh số ngẫu nhiên khác cho nhiễu khác, làm thêm vài phân khúc vượt ngưỡng sát nút:

- **Mùa vụ:** thêm BJ, EN, FM, FW (bản Python chỉ có thêm CM).
- **Đại dương xanh:** thêm AK, AW, BH, BM, BN, CH, CP (bản Python có thêm BN, CP, FW).

Nhiều ứng viên "không có nhãn" là phân khúc đã được cài một mẫu *khác*. Ví dụ CP là phân khúc minh họa vừa tăng trưởng vừa mua ngoài vùng; BN là phân khúc mua ngoài vùng. Vì vậy cách tính chặt làm precision trông thấp hơn thực tế.

---

## 6. So sánh tổng hợp

### 6.1 Tính năng

| Tính năng | Python | Rust |
|---|---|---|
| 4 detector, coverage, cổng bảo mật | Có | Có, cùng công thức và ngưỡng |
| Agent: guard, đối chiếu phạm vi, kiểm chứng, kiểm tra lời giải thích | Có | Có |
| LLM cục bộ qua Ollama, chọn GPU/CPU | Có | Có |
| Web: người xem/admin, nhập CSV, duyệt brief, nhật ký | Có | Có, cùng đường dẫn và template |
| Xuất DOCX / HTML | Có (python-docx) | Có (XML tự dựng) |
| Dòng lệnh (CLI) | Chỉ script benchmark và sinh dữ liệu | Đầy đủ: generate, qa, ask, serve, bench, llm-check |
| Thẻ hệ thống (`SYSTEM_CARD.md`), thẻ dữ liệu (`DATA_CARD.md`) | Có | Chưa có |
| Tự deploy khi đẩy lên GitHub | Không (deploy bằng `vercel` CLI) | Có |

### 6.2 Ưu và nhược điểm

**Bản Python**

- *Ưu:* mã ngắn (khoảng một nửa bản Rust); pandas và DuckDB giúp viết và kiểm tra công thức nhanh; sửa một ngưỡng hay thêm một chỉ số chỉ mất vài dòng; là bản gốc, có system card và data card; dữ liệu của nó là bộ được mô tả trong mọi tài liệu.
- *Nhược:* phụ thuộc nặng (khoảng 137 MB thư viện); khởi động chậm vì phải nạp pandas/DuckDB; tốn bộ nhớ hơn; mọi lỗi kiểu dữ liệu chỉ lộ ra khi chạy.

**Bản Rust**

- *Ưu:* một file chạy khoảng 10 MB, không cần cài Python; khởi động và trả lời nhanh hơn nhiều lần; ít bộ nhớ; trình biên dịch bắt lỗi kiểu trước khi chạy; có CLI đầy đủ; tự deploy khi đẩy code.
- *Nhược:* mã dài gấp đôi vì phải tự viết phần tổng hợp dữ liệu và DOCX; build bản release mất vài phút; thay đổi nhỏ cũng phải biên dịch lại; bộ sinh dữ liệu khác nên số liệu đánh giá không trùng với tài liệu của bản Python; chưa có system card riêng.

### 6.3 Rủi ro khi giữ cả hai bản

- **Lệch nhau theo thời gian.** Template, CSS, câu hỏi đánh giá và cấu hình đang được chép tay giữa hai repo. Mỗi lần sửa bản này mà quên bản kia, hai bản sẽ trả kết quả khác nhau mà không ai biết.
- **Hai bộ số liệu.** Khi mỗi bản dùng dữ liệu tự sinh, mọi con số trình bày (độ chính xác, số ứng viên, mã bằng chứng) phải ghi rõ lấy từ bản nào.
- **Hai lần làm việc.** Mỗi sửa lỗi phải làm hai lần, kèm hai bộ test.

## 7. Khuyến nghị

1. **Chọn một bản làm bản nộp chính.** Nên chọn bản Python: nó là bản gốc, có đầy đủ thẻ hệ thống và thẻ dữ liệu, và các con số trong mọi tài liệu đều lấy từ dữ liệu của nó. Bản Rust nên được giới thiệu như bản triển khai hiệu năng cao cho cùng thiết kế.
2. **Cho bản Rust dùng chung dữ liệu với bản Python** (đọc file CSV và truth manifest của bản Python thay vì tự sinh). Phép thử ở mục 3 cho thấy khi đó hai bản cho cùng ứng viên, cùng chỉ số và cùng điểm đánh giá.
3. **Dùng chung một schema kế hoạch:** hoặc bản Rust thêm `ranking` (và `assumptions` nếu muốn hiện giả định của model), hoặc bản Python bỏ ba trường thừa để nhanh hơn khoảng 1,5 lần ở bước lập kế hoạch (mục 4.2).
4. **Biến phép thử ở mục 3 thành test tự động:** chạy cả hai bản trên cùng dữ liệu và cùng bộ câu hỏi, so sánh danh sách ứng viên, chỉ số và mã bằng chứng. Test này sẽ bắt được mọi lệch logic giữa hai bản. Hiện mới có test so mã bằng chứng với giá trị bản Python tạo ra.
5. **Đưa phần dùng chung về một nơi** (template, CSS, JS, `config/`, `eval/questions.yaml`), ví dụ một thư mục chung được đồng bộ bằng script, để không phải chép tay.
6. **Viết system card cho bản Rust** hoặc dẫn về system card của bản Python, kèm số liệu riêng của nó.

## 8. Hạn chế chung của hệ thống

- **Lời giải thích của model có thể sai về ý.** Bộ kiểm tra chỉ bắt con số và mã bằng chứng không có thật, không bắt được câu sai về ý nghĩa. Ví dụ đã gặp: model viết rằng đỉnh mùa vụ "không lặp lại ở năm kiểm tra" trong khi số liệu cho thấy có lặp lại. Số liệu hiển thị dưới mỗi kết quả mới là căn cứ.
- **Model 1.5B hay tự mở rộng phạm vi.** Trong benchmark, 12 trên 17 kế hoạch do model lập phải được sửa lại cho khớp câu hỏi. Điểm "kế hoạch đúng 12/12" ở chế độ Thorough là điểm của model *cộng với* bước đối chiếu phạm vi.
- **Giá trị hóa đơn chỉ là đại diện cho cầu.** Nó không đo sản lượng, năng lực hay lợi nhuận; tăng trưởng có thể do giá; số người bán chỉ phản ánh việc có xuất hóa đơn.
- **Dữ liệu giả lập sạch hơn dữ liệu thật,** nên điểm của detector ở đây không áp dụng được cho dữ liệu thật.
- **Độ ổn định của chế độ LLM mới được đo hai lần.** Trước khi sửa lỗi lặp chữ (mục 9), bốn câu đổi qua lại giữa kế hoạch của model và kế hoạch theo từ khóa giữa các lần chạy. Sau khi sửa, hai lần chạy (mỗi bản một lần) cho cùng kết quả ở từng câu. Benchmark nên chạy nhiều lần và báo khoảng dao động.
- **Chưa chạy baseline "LLM đọc thẳng bảng tổng hợp, không dùng công cụ"** như đề cương đánh giá yêu cầu.

## 9. Các lỗi đã sửa khi lập tài liệu

Việc đo đạc để viết tài liệu này tìm ra bốn lỗi. Cả bốn đã được sửa ở cả hai bản (ngày 17/12/2026), có test, rồi đo lại.

| Lỗi | Ảnh hưởng | Cách sửa | Kết quả sau khi sửa |
|---|---|---|---|
| **Mã bằng chứng dùng hai hàm băm khác nhau** (Python SHA-1, Rust SHA-256) | Brief tạo ở bản này trích dẫn mã mà bản kia không nhận ra | Bản Rust chuyển sang SHA-1 (crate `sha1`) | Trên cùng dữ liệu, mọi mã trùng khớp. Test mới của bản Rust so mã với giá trị bản Python tạo ra (`EV-EMG-CP-59FAEE`, `EV-COV-ALLALL-33277E`) |
| **Lời giải thích bị loại bị tính là lỗi kiểm chứng bằng chứng** | Khi bộ kiểm tra loại đúng một lời giải thích sai, benchmark lại báo "kiểm chứng 11/12" dù mọi số liệu đều đúng | Lỗi của lời giải thích được ghi riêng (`narrative_issues`), không vào `issues`. Benchmark báo riêng số lời giải thích bị loại; trang Agent, brief và DOCX ghi thêm một câu khi lời giải thích của model bị thay | Kiểm chứng bằng chứng 12/12 ở cả hai bản; 1 lời giải thích bị loại được đếm riêng |
| **Model lặp một câu vô tận khi lập kế hoạch** | Model 1.5B viết lặp đi lặp lại một câu trong ô `clarification` cho tới khi chạm giới hạn token (có câu chạm cả 1.500 token). Kế hoạch bị cắt và bị bỏ, nên 3–4 câu hỏi dùng luật từ khóa thay vì model, và kết quả đổi giữa các lần chạy | Schema giới hạn độ dài: ô văn bản tự do tối đa 160 ký tự, mã bằng chứng 24 ký tự, mỗi danh sách tối đa bằng số giá trị hợp lệ (Ollama áp các giới hạn này khi sinh chữ). Giới hạn token của bước lập kế hoạch tăng từ 380 lên 512 để có dư. Phiên bản prompt lên `planner-1.2.0-local` | Câu từng chạm giới hạn giờ dừng ở 171 token. Cả 17/17 câu tới bước lập kế hoạch đều có kế hoạch của model (trước: 13–14) |
| **Thông báo chọn thiết bị của bản Rust làm tròn sai** (cùng lỗi đã sửa ở bản Python trước đó) | Có thể hiện "1.9 GB free VRAM < ~1.9 GB needed"; thông báo chạy GPU không nhắc phần VRAM dự phòng | Làm tròn xuống số VRAM trống khi hiển thị, so sánh với mức cần đã làm tròn, ghi rõ "+ 0.3 GB reserve" như bản Python | Test mới với 1.741, 1.945, 1.946 và 3.900 MB trống, cùng các giá trị như test của bản Python |

Sau khi sửa: bản Python có 67 test, bản Rust 52 test, tất cả đều đạt.

## Phụ lục. Biến môi trường

| Biến | Bản | Tác dụng |
|---|---|---|
| `VATOPP_ADMIN_PASSWORD` | Cả hai | Mật khẩu admin; để trống là tắt đăng nhập |
| `VATOPP_ADMIN_USER` | Cả hai | Tên đăng nhập admin, mặc định `admin` |
| `VATOPP_SESSION_SECRET` | Python | Khóa ký cookie phiên; nếu trống thì sinh ngẫu nhiên mỗi lần khởi động |
| `VATOPP_STATE_DIR` | Cả hai | Thư mục lưu bộ dữ liệu, lần chạy, duyệt, nhật ký |
| `VATOPP_READONLY` | Cả hai | `1` để bật chế độ chỉ đọc |
| `VATOPP_DISABLE_LLM` | Cả hai | `1` để tắt LLM, chỉ dùng chế độ Quick |
| `VATOPP_LLM_DEVICE` | Cả hai | `auto`, `gpu` hoặc `cpu` |
| `VATOPP_LLM_MODEL`, `VATOPP_OLLAMA_HOST` | Cả hai | Đổi model hoặc địa chỉ Ollama |
| `VATOPP_ROOT` | Rust | Thư mục gốc chứa `config/`, `data/`, `web/` |
| `PORT` | Rust | Cổng web khi chạy `vatopp` không kèm lệnh |
| `VERCEL` | Cả hai | Do Vercel đặt; bật chế độ chỉ đọc, tắt LLM |

Xem thêm: [README.md của bản Rust](../README.md); của bản Python: [README.md](https://github.com/GiaKhanh2474/VATOpportunity-Agent/blob/main/README.md), [SYSTEM_CARD.md](https://github.com/GiaKhanh2474/VATOpportunity-Agent/blob/main/SYSTEM_CARD.md), [data/DATA_CARD.md](https://github.com/GiaKhanh2474/VATOpportunity-Agent/blob/main/data/DATA_CARD.md).
