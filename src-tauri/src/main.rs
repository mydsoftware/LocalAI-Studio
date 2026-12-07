mod core;
mod download;
mod hardware;
mod models;
mod recommendation;
mod runtime;
mod storage;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Child;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, State};

#[derive(Default)]
struct AppState {
    running: Mutex<HashMap<String, Child>>,
    downloads: Mutex<HashMap<String, DownloadJob>>,
    download_controls: Mutex<HashMap<String, Arc<download::DownloadControl>>>,
    download_slots: DownloadSlots,
    db_path: Mutex<Option<PathBuf>>,
}

#[derive(Default)]
struct DownloadSlots {
    active: Mutex<usize>,
    changed: Condvar,
}

struct DownloadSlotGuard<'a> {
    slots: &'a DownloadSlots,
}

impl Drop for DownloadSlotGuard<'_> {
    fn drop(&mut self) {
        self.slots.release();
    }
}

impl DownloadSlots {
    fn acquire(&self, control: &download::DownloadControl) -> Result<(), String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "قفل صف دانلودها در دسترس نیست.".to_string())?;
        loop {
            control.wait_until_resumed()?;
            if *active < 2 {
                *active += 1;
                return Ok(());
            }
            let (next, _) = self
                .changed
                .wait_timeout(active, Duration::from_millis(100))
                .map_err(|_| "قفل صف دانلودها در دسترس نیست.".to_string())?;
            active = next;
        }
    }

    fn release(&self) {
        if let Ok(mut active) = self.active.lock() {
            *active = active.saturating_sub(1);
            self.changed.notify_one();
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct DownloadJob {
    id: String,
    url: String,
    destination: String,
    status: String,
    progress: f64,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    expected_sha256: Option<String>,
    speed_bytes_per_sec: u64,
    error: Option<String>,
}

#[derive(Serialize)]
struct RunningModel {
    id: String,
    pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatMessage {
    role: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[tauri::command]
fn scan_hardware() -> hardware::HardwareProfile {
    hardware::scan()
}

#[tauri::command]
fn hardware_capabilities() -> hardware::HardwareCapabilities {
    let profile = hardware::scan();
    hardware::capabilities(&profile)
}

#[tauri::command]
fn list_models() -> Vec<models::ModelDescriptor> {
    models::catalog()
}

#[tauri::command]
fn search_models(
    query: String,
    limit: Option<usize>,
) -> Result<Vec<models::ModelDescriptor>, String> {
    models::search_huggingface(query.trim(), limit.unwrap_or(12))
}

#[tauri::command]
fn inspect_model(model_id: String) -> Result<models::ModelDetails, String> {
    models::inspect_huggingface_model(model_id.trim())
}

#[tauri::command]
fn analyze_model(model_id: String) -> Result<models::ModelAnalysis, String> {
    let details = models::inspect_huggingface_model(model_id.trim())?;
    Ok(models::analyze_model(&details))
}

#[tauri::command]
fn recommend_model(model_id: String, variant_id: String) -> Option<recommendation::Recommendation> {
    let hw = hardware::scan();
    let model = models::catalog().into_iter().find(|m| m.id == model_id)?;
    let variant = model.variants.iter().find(|v| v.id == variant_id)?;
    Some(recommendation::recommend(&hw, &model, variant))
}

#[tauri::command]
fn recommend_model_v2(
    model_id: String,
    variant_id: String,
    requested_task: Option<String>,
) -> Option<recommendation::RecommendationV2> {
    let hw = hardware::scan();
    let model = models::catalog().into_iter().find(|m| m.id == model_id)?;
    let variant = model.variants.iter().find(|v| v.id == variant_id)?;
    Some(recommendation::recommend_v2(
        &hw,
        &model,
        variant,
        requested_task.as_deref(),
    ))
}

#[tauri::command]
fn recommend_huggingface_model(
    model_id: String,
    variant_file_name: String,
    requested_task: Option<String>,
) -> Result<recommendation::RecommendationV2, String> {
    let details = models::inspect_huggingface_model(model_id.trim())?;
    let file = details
        .files
        .iter()
        .find(|file| file.name == variant_file_name)
        .ok_or_else(|| "فایل انتخاب‌شده در اطلاعات فعلی Hugging Face پیدا نشد.".to_string())?;
    if file.format != "GGUF" {
        return Err(
            "در Runtime فعلی فقط Variantهای GGUF قابل پیشنهاد برای llama.cpp هستند.".into(),
        );
    }

    let analysis = models::analyze_model(&details);
    let analyzed = analysis
        .variants
        .iter()
        .find(|variant| variant.file_name == file.name);
    let model = models::ModelDescriptor {
        id: details.id.clone(),
        name: details
            .id
            .rsplit('/')
            .next()
            .unwrap_or(&details.id)
            .to_string(),
        author: details.author.clone().unwrap_or_default(),
        architecture: None,
        parameter_count: None,
        context_length: None,
        task: details.pipeline_tag.clone().unwrap_or_default(),
        variants: Vec::new(),
        downloads: details.downloads,
        likes: details.likes,
        tags: details.tags.clone(),
    };
    let variant = models::ModelVariant {
        id: file.name.clone(),
        format: file.format.clone(),
        quantization: analyzed.and_then(|item| item.quantization.clone()),
        file_size: file.size_bytes.unwrap_or(0),
        estimated_ram: 0,
        estimated_vram: 0,
    };
    Ok(recommendation::recommend_v2(
        &hardware::scan(),
        &model,
        &variant,
        requested_task.as_deref(),
    ))
}

#[tauri::command]
fn smart_install_plan(
    model_id: String,
    variant_id: String,
) -> Result<core::InstallationPlan, String> {
    let hw = hardware::scan();
    let model = models::catalog()
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| "مدل در کاتالوگ محلی پیدا نشد.".to_string())?;
    let variant = model
        .variants
        .iter()
        .find(|v| v.id == variant_id)
        .ok_or_else(|| "Variant انتخاب‌شده پیدا نشد.".to_string())?;
    Ok(core::create_install_plan(&hw, &model, variant))
}

#[tauri::command]
fn download_model(
    url: String,
    destination: String,
    expected_sha256: Option<String>,
) -> Result<download::DownloadResult, String> {
    download::download(
        &url,
        &PathBuf::from(destination),
        expected_sha256.as_deref(),
    )
}

#[tauri::command]
fn start_download(
    app: tauri::AppHandle,
    state: State<AppState>,
    url: String,
    destination: String,
    expected_sha256: Option<String>,
) -> Result<String, String> {
    if url.trim().is_empty() || destination.trim().is_empty() {
        return Err("آدرس دانلود و مسیر ذخیره‌سازی الزامی هستند.".into());
    }
    download::validate_download_url(url.trim())?;
    if let Some(expected) = expected_sha256.as_deref() {
        download::validate_download_checksum(expected)?;
    }
    let id = uuid::Uuid::new_v4().to_string();
    let control = Arc::new(download::DownloadControl::default());
    let job = DownloadJob {
        id: id.clone(),
        url: url.clone(),
        destination: destination.clone(),
        status: "QUEUED".into(),
        progress: 0.0,
        downloaded_bytes: 0,
        total_bytes: None,
        expected_sha256: expected_sha256.clone(),
        speed_bytes_per_sec: 0,
        error: None,
    };
    let database_path = state
        .db_path
        .lock()
        .map_err(|_| "قفل مسیر پایگاه داده در دسترس نیست.")?
        .clone()
        .ok_or_else(|| "پایگاه داده هنوز آماده نیست؛ دانلود ثبت نشد.".to_string())?;

    let mut jobs = state
        .downloads
        .lock()
        .map_err(|_| "قفل دانلودها در دسترس نیست.")?;
    let mut controls = state
        .download_controls
        .lock()
        .map_err(|_| "قفل کنترل دانلودها در دسترس نیست.")?;

    // Persist before publishing the job to the in-memory queues.
    storage::save_download(
        &database_path,
        &storage::DownloadRecord {
            id: job.id.clone(),
            url: job.url.clone(),
            destination: job.destination.clone(),
            status: job.status.clone(),
            progress: job.progress,
            downloaded_bytes: job.downloaded_bytes,
            total_bytes: job.total_bytes,
            expected_sha256: job.expected_sha256.clone(),
            error: job.error.clone(),
        },
    )
    .map_err(|e| format!("ذخیره وضعیت دانلود ناموفق بود: {e}"))?;

    jobs.insert(id.clone(), job.clone());
    controls.insert(id.clone(), control.clone());
    drop(controls);
    drop(jobs);

    let job_id = id.clone();
    std::thread::spawn(move || {
        let app_for_progress = app.clone();
        if let Err(error) = app.state::<AppState>().download_slots.acquire(&control) {
            if let Ok(mut jobs) = app.state::<AppState>().downloads.lock() {
                if let Some(job) = jobs.get_mut(&job_id) {
                    job.status = if control.is_cancelled() {
                        "CANCELLED"
                    } else {
                        "FAILED"
                    }
                    .into();
                    job.error = Some(error);
                    let snapshot = job.clone();
                    drop(jobs);
                    let mut snapshot = snapshot;
                    if let Err(persist_error) = persist_download_job(&app, &snapshot) {
                        snapshot.error = Some(format!(
                            "{} | هشدار ذخیره‌سازی: {persist_error}",
                            snapshot.error.as_deref().unwrap_or("دانلود متوقف شد")
                        ));
                    }
                    let _ = app.emit("download://progress", snapshot);
                }
            }
            if let Ok(mut controls) = app.state::<AppState>().download_controls.lock() {
                controls.remove(&job_id);
            }
            return;
        }
        if let Ok(mut jobs) = app.state::<AppState>().downloads.lock() {
            if let Some(job) = jobs.get_mut(&job_id) {
                job.status = "DOWNLOADING".into();
            }
        }
        let app_state = app.state::<AppState>();
        let _slot_guard = DownloadSlotGuard {
            slots: &app_state.download_slots,
        };
        let started = Instant::now();
        let mut last_bytes = 0u64;
        let mut last_tick = Instant::now();
        let result = download::download_with_control(
            &url,
            &PathBuf::from(&destination),
            expected_sha256.as_deref(),
            &control,
            |progress| {
                let now = Instant::now();
                let elapsed = now.duration_since(last_tick).as_secs_f64();
                let speed = if elapsed > 0.0 {
                    ((progress.downloaded_bytes.saturating_sub(last_bytes)) as f64 / elapsed) as u64
                } else {
                    0
                };
                last_bytes = progress.downloaded_bytes;
                last_tick = now;
                if let Ok(mut jobs) = app_for_progress.state::<AppState>().downloads.lock() {
                    if let Some(job) = jobs.get_mut(&job_id) {
                        job.downloaded_bytes = progress.downloaded_bytes;
                        job.total_bytes = progress.total_bytes;
                        job.progress = progress
                            .total_bytes
                            .filter(|total| *total > 0)
                            .map(|total| {
                                (progress.downloaded_bytes as f64 / total as f64 * 100.0)
                                    .clamp(0.0, 100.0)
                            })
                            .unwrap_or(0.0);
                        job.speed_bytes_per_sec = speed;
                        if job.status != "PAUSED" {
                            job.status = "DOWNLOADING".into();
                        }
                        let snapshot = job.clone();
                        drop(jobs);
                        let mut snapshot = snapshot;
                        if let Err(persist_error) =
                            persist_download_job(&app_for_progress, &snapshot)
                        {
                            snapshot.error =
                                Some(format!("هشدار ذخیره‌سازی وضعیت دانلود: {persist_error}"));
                        }
                        let _ = app_for_progress.emit("download://progress", snapshot);
                    }
                }
            },
        );
        if let Ok(mut jobs) = app.state::<AppState>().downloads.lock() {
            if let Some(job) = jobs.get_mut(&job_id) {
                match result {
                    Ok(result) => {
                        job.status = "COMPLETED".into();
                        job.progress = 100.0;
                        job.downloaded_bytes = result.bytes;
                        job.error = None;
                    }
                    Err(error) => {
                        job.status = if control.is_cancelled() {
                            "CANCELLED"
                        } else {
                            "FAILED"
                        }
                        .into();
                        job.error = Some(error);
                    }
                }
                job.speed_bytes_per_sec = 0;
                let snapshot = job.clone();
                drop(jobs);
                let mut snapshot = snapshot;
                if let Err(persist_error) = persist_download_job(&app, &snapshot) {
                    snapshot.error = Some(format!(
                        "{} | هشدار ذخیره‌سازی: {persist_error}",
                        snapshot.error.as_deref().unwrap_or("وضعیت نهایی دانلود")
                    ));
                }
                let _ = app.emit("download://progress", snapshot);
            }
        }
        if let Ok(mut controls) = app.state::<AppState>().download_controls.lock() {
            controls.remove(&job_id);
        }
        let _elapsed = started.elapsed();
    });
    Ok(id)
}

#[tauri::command]
fn list_downloads(state: State<AppState>) -> Result<Vec<DownloadJob>, String> {
    let jobs = state
        .downloads
        .lock()
        .map_err(|_| "قفل دانلودها در دسترس نیست.")?;
    Ok(jobs.values().cloned().collect())
}

fn persist_download_job(app: &tauri::AppHandle, job: &DownloadJob) -> Result<(), String> {
    let state = app.state::<AppState>();
    let path = state
        .db_path
        .lock()
        .map_err(|_| "قفل مسیر پایگاه داده در دسترس نیست.".to_string())?
        .clone()
        .ok_or_else(|| "مسیر پایگاه داده تنظیم نشده است.".to_string())?;
    storage::save_download(
        &path,
        &storage::DownloadRecord {
            id: job.id.clone(),
            url: job.url.clone(),
            destination: job.destination.clone(),
            status: job.status.clone(),
            progress: job.progress,
            downloaded_bytes: job.downloaded_bytes,
            total_bytes: job.total_bytes,
            error: job.error.clone(),
        },
    )
    .map_err(|error| format!("ذخیره وضعیت دانلود ناموفق بود: {error}"))
}

#[tauri::command]
fn pause_download(app: tauri::AppHandle, id: String, state: State<AppState>) -> Result<(), String> {
    let controls = state
        .download_controls
        .lock()
        .map_err(|_| "قفل کنترل دانلودها در دسترس نیست.")?;
    let control = controls
        .get(&id)
        .cloned()
        .ok_or_else(|| "دانلود فعالی با این شناسه پیدا نشد.".to_string())?;
    control.set_paused(true);
    drop(controls);
    let mut jobs = state
        .downloads
        .lock()
        .map_err(|_| "قفل دانلودها در دسترس نیست.")?;
    let job = jobs
        .get_mut(&id)
        .ok_or_else(|| "دانلود پیدا نشد.".to_string())?;
    if !matches!(job.status.as_str(), "QUEUED" | "DOWNLOADING" | "PAUSED") {
        control.set_paused(false);
        return Err("این دانلود دیگر فعال نیست.".into());
    }
    let previous_status = job.status.clone();
    job.status = "PAUSED".into();
    let snapshot = job.clone();
    drop(jobs);
    if let Err(error) = persist_download_job(&app, &snapshot) {
        control.set_paused(false);
        if let Ok(mut jobs) = state.downloads.lock() {
            if let Some(job) = jobs.get_mut(&id) {
                if job.status == "PAUSED" {
                    job.status = previous_status;
                }
            }
        }
        return Err(error);
    }
    let _ = app.emit("download://progress", snapshot);
    Ok(())
}

#[tauri::command]
fn resume_download(
    app: tauri::AppHandle,
    id: String,
    state: State<AppState>,
) -> Result<(), String> {
    let controls = state
        .download_controls
        .lock()
        .map_err(|_| "قفل کنترل دانلودها در دسترس نیست.")?;
    let control = controls
        .get(&id)
        .cloned()
        .ok_or_else(|| "دانلود فعالی با این شناسه پیدا نشد.".to_string())?;
    drop(controls);
    let mut jobs = state
        .downloads
        .lock()
        .map_err(|_| "قفل دانلودها در دسترس نیست.")?;
    let job = jobs
        .get_mut(&id)
        .ok_or_else(|| "دانلود پیدا نشد.".to_string())?;
    if job.status != "PAUSED" {
        return Err("فقط دانلود متوقف‌شده قابل ادامه است.".into());
    }
    let resumed_status = if job.downloaded_bytes == 0 && job.total_bytes.is_none() {
        "QUEUED".to_string()
    } else {
        "DOWNLOADING".to_string()
    };
    job.status = resumed_status.clone();
    let snapshot = job.clone();
    drop(jobs);
    if let Err(error) = persist_download_job(&app, &snapshot) {
        if let Ok(mut jobs) = state.downloads.lock() {
            if let Some(job) = jobs.get_mut(&id) {
                if job.status == resumed_status {
                    job.status = "PAUSED".into();
                }
            }
        }
        return Err(error);
    }
    control.set_paused(false);
    let _ = app.emit("download://progress", snapshot);
    Ok(())
}

#[tauri::command]
fn cancel_download(id: String, state: State<AppState>) -> Result<(), String> {
    let controls = state
        .download_controls
        .lock()
        .map_err(|_| "قفل کنترل دانلودها در دسترس نیست.")?;
    let control = controls
        .get(&id)
        .ok_or_else(|| "دانلود فعالی با این شناسه پیدا نشد.".to_string())?;
    control.cancel();
    control.set_paused(false);
    Ok(())
}

#[cfg(test)]
mod download_queue_tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn download_queue_never_exceeds_two_active_slots() {
        let slots = Arc::new(DownloadSlots::default());
        let first = download::DownloadControl::default();
        let second = download::DownloadControl::default();
        let third = download::DownloadControl::default();

        slots.acquire(&first).unwrap();
        slots.acquire(&second).unwrap();

        let worker_slots = Arc::clone(&slots);
        let (entered_tx, entered_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            worker_slots.acquire(&third).unwrap();
            entered_tx.send(()).unwrap();
            worker_slots.release();
        });

        assert!(entered_rx.recv_timeout(Duration::from_millis(150)).is_err());
        slots.release();
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.join().unwrap();
        slots.release();
    }

    #[test]
    fn cancelled_queued_download_does_not_take_a_slot() {
        let slots = Arc::new(DownloadSlots::default());
        let first = download::DownloadControl::default();
        let second = download::DownloadControl::default();
        let queued = Arc::new(download::DownloadControl::default());

        slots.acquire(&first).unwrap();
        slots.acquire(&second).unwrap();

        let worker_slots = Arc::clone(&slots);
        let worker_control = Arc::clone(&queued);
        let worker = std::thread::spawn(move || worker_slots.acquire(&worker_control));

        std::thread::sleep(Duration::from_millis(100));
        queued.cancel();
        assert!(worker.join().unwrap().is_err());
        slots.release();
        slots.release();

        let active = slots.active.lock().unwrap();
        assert_eq!(*active, 0);
    }
}

#[tauri::command]
fn runtime_status() -> Vec<runtime::RuntimeStatus> {
    runtime::detect_all()
}

#[tauri::command]
fn runtime_health(port: Option<u16>) -> bool {
    runtime::health_check(port.unwrap_or(1234))
}

#[tauri::command]
fn running_models(state: State<AppState>) -> Vec<RunningModel> {
    let mut running = state.running.lock().expect("running mutex poisoned");
    running.retain(|_, child| child.try_wait().ok().flatten().is_none());
    running
        .iter()
        .map(|(id, child)| RunningModel {
            id: id.clone(),
            pid: child.id(),
        })
        .collect()
}

#[tauri::command]
fn start_model(
    model_path: String,
    config: Option<core::InferenceConfig>,
    state: State<AppState>,
) -> Result<RunningModel, String> {
    let canonical = PathBuf::from(&model_path)
        .canonicalize()
        .map_err(|_| "مسیر مدل معتبر نیست یا فایل در دسترس نیست.".to_string())?;
    let id = canonical.display().to_string();
    let mut running = state
        .running
        .lock()
        .map_err(|_| "قفل Process Manager خراب است.")?;
    if let Some(child) = running.get_mut(&id) {
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            return Ok(RunningModel {
                id,
                pid: child.id(),
            });
        }
    }
    let child = runtime::launch_server(&canonical, &config.unwrap_or_default(), 1234)?;
    let pid = child.id();
    running.insert(id.clone(), child);
    Ok(RunningModel { id, pid })
}

#[tauri::command]
fn stop_model(model_path: String, state: State<AppState>) -> Result<bool, String> {
    let id = PathBuf::from(&model_path)
        .canonicalize()
        .map(|p| p.display().to_string())
        .unwrap_or(model_path);
    let mut running = state
        .running
        .lock()
        .map_err(|_| "قفل Process Manager خراب است.".to_string())?;
    if let Some(mut child) = running.remove(&id) {
        runtime::stop_child(&mut child)?;
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
fn chat_completion(messages: Vec<ChatMessage>) -> Result<String, String> {
    if messages.is_empty() {
        return Err("حداقل یک پیام لازم است.".into());
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|e| format!("ساخت کلاینت گفتگو ناموفق بود: {e}"))?;
    let response = client
        .post("http://127.0.0.1:1234/v1/chat/completions")
        .json(&serde_json::json!({ "model": "local-model", "messages": messages, "stream": false }))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Runtime پاسخ نداد: {e}"))?;
    let body: ChatResponse = response
        .json()
        .map_err(|e| format!("پاسخ Runtime قابل خواندن نیست: {e}"))?;
    body.choices
        .into_iter()
        .next()
        .map(|c| c.message.content)
        .ok_or_else(|| "Runtime پاسخ متنی برنگرداند.".into())
}

fn main() {
    tauri::Builder::default()
        .manage(AppState::default())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| format!("مسیر داده برنامه در دسترس نیست: {e}"))?;
            std::fs::create_dir_all(&data_dir)?;
            let database_path = data_dir.join("localai-studio.db");
            storage::initialize(&database_path)?;
            storage::recover_interrupted_downloads(&database_path)?;
            let app_state = app.state::<AppState>();
            *app_state
                .db_path
                .lock()
                .map_err(|_| "قفل مسیر پایگاه داده در دسترس نیست.")? = Some(database_path.clone());
            let restored = storage::list_downloads(&database_path)?;
            let mut jobs = app_state
                .downloads
                .lock()
                .map_err(|_| "قفل دانلودها در دسترس نیست.")?;
            for record in restored {
                jobs.insert(
                    record.id.clone(),
                    DownloadJob {
                        id: record.id,
                        url: record.url,
                        destination: record.destination,
                        status: record.status,
                        progress: record.progress,
                        downloaded_bytes: record.downloaded_bytes,
                        total_bytes: record.total_bytes,
                        expected_sha256: record.expected_sha256,
                        speed_bytes_per_sec: 0,
                        error: record.error,
                    },
                );
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            scan_hardware,
            hardware_capabilities,
            list_models,
            search_models,
            inspect_model,
            analyze_model,
            recommend_model,
            recommend_model_v2,
            recommend_huggingface_model,
            smart_install_plan,
            download_model,
            start_download,
            list_downloads,
            pause_download,
            resume_download,
            cancel_download,
            runtime_status,
            runtime_health,
            running_models,
            start_model,
            stop_model,
            chat_completion
        ])
        .run(tauri::generate_context!())
        .expect("اجرای LocalAI Studio ناموفق بود");
}
