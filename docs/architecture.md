# معماری فنی LocalAI Studio

## وضعیت فعلی

این سند معماری پیاده‌سازی فعلی را از نقشه راه آینده جدا می‌کند. وجود یک مورد در نقشه راه به معنی پیاده‌سازی‌شدن آن نیست.

### لایه‌ها

- **رابط کاربری:** React + TypeScript + Vite؛ ارتباط با میزبان دسکتاپ از طریق Tauri invoke.
- **مرز فرمان‌ها:** توابع `#[tauri::command]` در `src-tauri/src/main.rs` ورودی UI را به ماژول‌های دامنه هدایت می‌کنند.
- **هسته Rust:** ماژول‌های `hardware`، `models`، `recommendation`، `core`، `download` و `runtime`.
- **داده:** SQLite از طریق `rusqlite`؛ فایل پایگاه داده در مسیر App Data سیستم‌عامل قرار می‌گیرد.
- **اجرای مدل:** نسخه فعلی فقط مسیر اجرای GGUF با `llama-server` را پیاده‌سازی کرده است.

## قراردادهای فعلی رابط و Backend

نام فرمان‌های Tauri ثبت‌شده در حال حاضر:

| فرمان | ورودی اصلی | خروجی |
|---|---|---|
| `scan_hardware` | ندارد | HardwareProfile |
| `list_models` | ندارد | فهرست مدل‌های کاتالوگ محلی |
| `search_models` | query, limit | فهرست نتایج Hugging Face |
| `recommend_model` | model_id, variant_id | Recommendation یا null |
| `smart_install_plan` | model_id, variant_id | InstallationPlan یا خطا |
| `download_model` | url, destination, expected_sha256 | DownloadResult یا خطا |
| `runtime_status` | ندارد | فهرست وضعیت Runtime |
| `runtime_health` | port اختیاری | boolean |
| `running_models` | ندارد | فهرست Processهای تحت مدیریت |
| `start_model` | model_path, config اختیاری | شناسه و PID یا خطا |
| `stop_model` | model_path | boolean یا خطا |
| `chat_completion` | messages | متن پاسخ یا خطا |

### سیاست خطا

- فرمان‌هایی که امکان شکست عملیاتی دارند باید خطای قابل نمایش برگردانند؛ خطا نباید به موفقیت ظاهری تبدیل شود.
- در کد فعلی بیشتر خطاها به‌صورت `Result<T, String>` هستند. این قرارداد برای نسخه فعلی حفظ شده، اما برای API عمومی و UI چندزبانه باید به کد خطا و پیام قابل ترجمه ارتقا یابد.
- قفل Poison‌شده نباید باعث panic در فرمان‌های قابل فراخوانی از UI شود؛ استفاده از `expect` در مسیر فرمان باید حذف شود.
- خطاهای شبکه، Runtime و فایل باید در مرز همان عملیات با زمینه کافی مدیریت شوند و اطلاعات محرمانه در Log قرار نگیرند.

## پایگاه داده و مهاجرت

- موتور: SQLite با `rusqlite`.
- Foreign Keys فعال و Journal Mode برابر WAL است.
- شماره نسخه Schema با `PRAGMA user_version` نگهداری می‌شود.
- مهاجرت نسخه ۱ به‌صورت تراکنشی اجرا می‌شود؛ اجرای مجدد روی نسخه جاری باید بی‌خطر باشد.
- اجرای برنامه روی دیتابیسی با نسخه جدیدتر از نسخه پشتیبانی‌شده باید متوقف شود، نه اینکه Schema ناشناخته را دستکاری کند.
- تغییرات بعدی Schema باید با افزایش نسخه و مهاجرت مستقل و آزمون‌شده انجام شوند.

## مرزهای امنیتی

- API مدل محلی باید به loopback محدود بماند، مگر اینکه کاربر صریحاً دسترسی شبکه را فعال کند.
- ورودی مسیر فایل و URL باید اعتبارسنجی شود؛ مسیر مقصد دانلود و اجرای Runtime باید کنترل شوند.
- آرگومان‌های Process باید به‌صورت آرایه‌ای به Command داده شوند، نه از طریق shell string.
- Tokenها، کلیدها، محتوای گفتگو و اطلاعات حساس نباید وارد Log شوند.
- CSP فعلی در پیکربندی Tauri غیرفعال است؛ پیش از انتشار Production باید سیاست CSP محدود و متناسب با منابع واقعی UI تعریف شود.

## شکاف‌های شناخته‌شده و کارهای بعدی

1. تبدیل خطاهای String به ساختار پایدار شامل `code`، `message` و جزئیات امن.
2. حذف panicهای قابل اجتناب در فرمان‌های Tauri و مدیریت وضعیت قفل‌ها.
3. جداسازی مدیریت Process از `main.rs` و تعریف چرخه عمر مطمئن برای فرایندهای فرزند.
4. مهاجرت‌های افزایشی برای Schemaهای بعدی، همراه با تست ارتقا از نسخه‌های قبلی.
5. محدودسازی CSP و بازبینی مجوزهای Tauri.
6. افزودن تست قرارداد برای فرمان‌ها و تست یکپارچه پایگاه داده.
7. افزودن lint و test به CI فرانت‌اند؛ CI فعلی فقط build فرانت‌اند و check/test/clippy/fmt سمت Rust را اجرا می‌کند.
8. تفکیک سرویس‌های شبکه و دانلود از منطق فرمان‌ها برای امکان تزریق وابستگی و تست آفلاین.

## نقشه جریان داده

```text
React UI
  │ Tauri invoke
  ▼
Command boundary (main.rs)
  ├── hardware ──> HardwareProfile
  ├── models ────> Hugging Face API / local catalog
  ├── recommendation + core ──> Recommendation / Install Plan
  ├── download ──> HTTP(S) + temporary file + SHA-256
  ├── runtime ───> llama-server process + local health endpoint
  └── storage ───> SQLite (App Data)
```
