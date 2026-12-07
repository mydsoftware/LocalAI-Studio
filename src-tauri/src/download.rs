use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct DownloadResult {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub resumed: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Default)]
pub struct DownloadControl {
    cancelled: std::sync::atomic::AtomicBool,
    paused: std::sync::atomic::AtomicBool,
}

impl DownloadControl {
    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused
            .store(paused, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn wait_until_resumed(&self) -> Result<(), String> {
        while self.paused.load(std::sync::atomic::Ordering::SeqCst) {
            if self.is_cancelled() {
                return Err("دانلود توسط کاربر لغو شد.".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if self.is_cancelled() {
            return Err("دانلود توسط کاربر لغو شد.".into());
        }
        Ok(())
    }
}

pub fn validate_download_url(url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "URL دانلود معتبر نیست.".to_string())?;
    if matches!(parsed.scheme(), "https" | "http") && parsed.host_str().is_some() {
        Ok(())
    } else {
        Err("فقط URLهای HTTP/HTTPS مجاز هستند.".into())
    }
}

pub fn validate_download_checksum(expected: &str) -> Result<(), String> {
    if expected.len() == 64 && expected.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("SHA-256 مورد انتظار باید دقیقاً ۶۴ رقم هگزادسیمال باشد.".into())
    }
}

fn parse_content_range(value: &str) -> Result<(u64, u64), String> {
    let range = value
        .strip_prefix("bytes ")
        .ok_or_else(|| "هدر Content-Range معتبر نیست.".to_string())?;
    let (span, _) = range
        .split_once('/')
        .ok_or_else(|| "هدر Content-Range فاقد اندازه کل است.".to_string())?;
    let (start, end) = span
        .split_once('-')
        .ok_or_else(|| "بازه Content-Range معتبر نیست.".to_string())?;
    let start = start
        .parse::<u64>()
        .map_err(|_| "شروع Content-Range معتبر نیست.".to_string())?;
    let end = end
        .parse::<u64>()
        .map_err(|_| "پایان Content-Range معتبر نیست.".to_string())?;
    if end < start {
        return Err("بازه Content-Range معکوس است.".into());
    }
    Ok((start, end))
}

fn validate_available_space(
    available_bytes: Option<u64>,
    required_bytes: Option<u64>,
) -> Result<(), String> {
    let (Some(available), Some(required)) = (available_bytes, required_bytes) else {
        return Ok(());
    };
    if available < required {
        return Err(format!(
            "فضای خالی دیسک کافی نیست؛ {} بایت لازم است و {} بایت در دسترس است.",
            required, available
        ));
    }
    Ok(())
}

fn available_space_for(path: &Path) -> Option<u64> {
    let target = path.parent()?.canonicalize().ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|disk| target.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().components().count())
        .map(|disk| disk.available_space())
}

fn safe_destination(destination: &Path) -> Result<PathBuf, String> {
    if destination.as_os_str().is_empty() {
        return Err("مسیر مقصد دانلود خالی است.".into());
    }
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("ساخت پوشه مقصد ناموفق بود: {e}"))?;
    Ok(destination.to_path_buf())
}

pub fn download(
    url: &str,
    destination: &Path,
    expected_sha256: Option<&str>,
) -> Result<DownloadResult, String> {
    download_with_control(
        url,
        destination,
        expected_sha256,
        &DownloadControl::default(),
        |_| {},
    )
}

pub fn download_with_control<F>(
    url: &str,
    destination: &Path,
    expected_sha256: Option<&str>,
    control: &DownloadControl,
    mut on_progress: F,
) -> Result<DownloadResult, String>
where
    F: FnMut(DownloadProgress),
{
    validate_download_url(url)?;
    if let Some(expected) = expected_sha256 {
        validate_download_checksum(expected)?;
    }

    let destination = safe_destination(destination)?;
    let temp = destination.with_extension("part");
    let existing = fs::metadata(&temp)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let client = Client::builder()
        .timeout(Duration::from_secs(3600))
        .user_agent("LocalAI-Studio/1.0")
        .build()
        .map_err(|e| format!("ساخت کلاینت دانلود ناموفق بود: {e}"))?;

    let mut request = client.get(url);
    if existing > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={existing}-"));
    }
    let mut response = request
        .send()
        .map_err(|e| format!("دانلود ناموفق بود: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("سرور دانلود پاسخ ناموفق داد: HTTP {status}"));
    }

    let response_length = response.content_length();
    validate_available_space(available_space_for(&destination), response_length)?;

    let resumed = if status == reqwest::StatusCode::PARTIAL_CONTENT {
        let header = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| "سرور پاسخ 206 داد اما Content-Range معتبر نفرستاد.".to_string())?;
        let (start, _) = parse_content_range(header)?;
        if start != existing {
            return Err(format!(
                "سرور دانلود را از بایت {start} ادامه داد، در حالی که انتظار {existing} می‌رفت."
            ));
        }
        true
    } else {
        false
    };

    let mut file = if resumed {
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&temp)
            .map_err(|e| format!("بازکردن فایل ادامه دانلود ناموفق بود: {e}"))?;
        file.seek(SeekFrom::End(0))
            .map_err(|e| format!("تنظیم موقعیت فایل ناموفق بود: {e}"))?;
        file
    } else {
        File::create(&temp).map_err(|e| format!("ساخت فایل موقت ناموفق بود: {e}"))?
    };

    let mut hasher = Sha256::new();
    let mut total = if resumed { existing } else { 0 };
    if resumed {
        let mut prefix =
            File::open(&temp).map_err(|e| format!("خواندن فایل قبلی دانلود ناموفق بود: {e}"))?;
        let mut buffer = vec![0u8; 1024 * 1024];
        loop {
            let read = prefix
                .read(&mut buffer)
                .map_err(|e| format!("محاسبه SHA-256 بخش قبلی ناموفق بود: {e}"))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
    }

    let total_bytes = response_length.map(|length| {
        if resumed {
            existing.saturating_add(length)
        } else {
            length
        }
    });
    on_progress(DownloadProgress {
        downloaded_bytes: total,
        total_bytes,
    });
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        control.wait_until_resumed()?;
        let read = response
            .read(&mut buffer)
            .map_err(|e| format!("خواندن دانلود ناموفق بود: {e}"))?;
        if read == 0 {
            break;
        }
        // A pause or cancellation may arrive while the blocking socket read is in flight.
        control.wait_until_resumed()?;
        file.write_all(&buffer[..read])
            .map_err(|e| format!("نوشتن فایل مدل ناموفق بود: {e}"))?;
        hasher.update(&buffer[..read]);
        total += read as u64;
        on_progress(DownloadProgress {
            downloaded_bytes: total,
            total_bytes,
        });
    }
    file.flush()
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("ثبت فایل دانلود ناموفق بود: {e}"))?;

    let sha256 = format!("{:x}", hasher.finalize());
    if let Some(expected) = expected_sha256 {
        if !expected.eq_ignore_ascii_case(&sha256) {
            let _ = fs::remove_file(&temp);
            return Err(format!(
                "اعتبارسنجی SHA-256 شکست خورد؛ فایل موقت حذف شد. مقدار دریافت‌شده: {sha256}"
            ));
        }
    }

    fs::rename(&temp, &destination).map_err(|e| format!("ثبت فایل نهایی ناموفق بود: {e}"))?;
    Ok(DownloadResult {
        path: destination.display().to_string(),
        bytes: total,
        sha256,
        resumed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_download_when_known_required_size_exceeds_available_space() {
        assert!(validate_available_space(Some(99), Some(100)).is_err());
        assert!(validate_available_space(Some(100), Some(100)).is_ok());
    }

    #[test]
    fn skips_space_preflight_when_size_or_disk_information_is_unknown() {
        assert!(validate_available_space(None, Some(100)).is_ok());
        assert!(validate_available_space(Some(100), None).is_ok());
    }

    #[test]
    fn cancellation_interrupts_a_paused_download_wait() {
        let control = DownloadControl::default();
        control.set_paused(true);
        control.cancel();
        assert!(control.wait_until_resumed().is_err());
    }

    #[test]
    fn paused_download_wait_resumes_after_unpause() {
        let control = std::sync::Arc::new(DownloadControl::default());
        control.set_paused(true);
        let worker_control = std::sync::Arc::clone(&control);
        let worker = std::thread::spawn(move || worker_control.wait_until_resumed());
        std::thread::sleep(Duration::from_millis(30));
        control.set_paused(false);
        assert!(worker.join().unwrap().is_ok());
    }

    #[test]
    fn rejects_unsupported_scheme() {
        assert!(validate_download_url("ftp://example.com/model.gguf").is_err());
        assert!(validate_download_url("file:///tmp/model.gguf").is_err());
    }

    #[test]
    fn accepts_http_and_https_urls() {
        assert!(validate_download_url("https://example.com/model.gguf").is_ok());
        assert!(validate_download_url("http://localhost:8080/model.gguf").is_ok());
    }

    #[test]
    fn validates_sha256_shape() {
        assert!(validate_download_checksum(&"a".repeat(64)).is_ok());
        assert!(validate_download_checksum("xyz").is_err());
        assert!(validate_download_checksum(&"g".repeat(64)).is_err());
    }

    #[test]
    fn parses_content_range() {
        assert_eq!(parse_content_range("bytes 10-19/100").unwrap(), (10, 19));
        assert!(parse_content_range("bytes 19-10/100").is_err());
        assert!(parse_content_range("items 10-19/100").is_err());
    }

    #[test]
    fn creates_nested_destination_parent() {
        let root = std::env::temp_dir().join(format!("localai-studio-test-{}", std::process::id()));
        let path = root.join("nested/model.gguf");
        let result = safe_destination(&path);
        assert!(result.is_ok());
        assert!(path.parent().is_some_and(Path::exists));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn accepts_destination_in_current_directory() {
        assert!(safe_destination(Path::new("model.gguf")).is_ok());
    }

    fn test_directory(name: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "localai-download-{name}-{}-{nonce}",
            std::process::id()
        ))
    }

    fn serve_once(body: &'static [u8]) -> (String, std::thread::JoinHandle<()>) {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            use std::io::Read as _;
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                if stream.read(&mut byte).unwrap() == 0 {
                    break;
                }
                request.push(byte[0]);
            }
            let request = String::from_utf8_lossy(&request);
            let range = request.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("range")
                    .then(|| {
                        value
                            .trim()
                            .strip_prefix("bytes=")?
                            .trim_end_matches('-')
                            .parse::<usize>()
                            .ok()
                    })
                    .flatten()
            });
            let start = range.unwrap_or(0).min(body.len());
            let payload = &body[start..];
            if range.is_some() {
                write!(
                    stream,
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                    payload.len(),
                    start,
                    body.len().saturating_sub(1),
                    body.len()
                ).unwrap();
            } else {
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                )
                .unwrap();
            }
            stream.write_all(payload).unwrap();
            stream.flush().unwrap();
        });
        (format!("http://{address}/model.gguf"), handle)
    }

    fn serve_in_two_chunks(
        body: &'static [u8],
    ) -> (
        String,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
        std::thread::JoinHandle<()>,
    ) {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (first_sent_tx, first_sent_rx) = std::sync::mpsc::channel();
        let (continue_tx, continue_rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            use std::io::Read as _;
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                if stream.read(&mut byte).unwrap() == 0 {
                    break;
                }
                request.push(byte[0]);
            }
            let split = body.len() / 2;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body[..split]).unwrap();
            stream.flush().unwrap();
            first_sent_tx.send(()).unwrap();
            let _ = continue_rx.recv_timeout(Duration::from_secs(3));
            let _ = stream.write_all(&body[split..]);
            let _ = stream.flush();
        });
        (
            format!("http://{address}/model.gguf"),
            first_sent_rx,
            continue_tx,
            handle,
        )
    }

    #[test]
    fn pause_waits_for_in_flight_chunk_and_resume_completes_download() {
        let body = b"first-half-second-half";
        let (url, first_sent, continue_server, server) = serve_in_two_chunks(body);
        let root = test_directory("pause-resume-http");
        let destination = root.join("model.gguf");
        let control = std::sync::Arc::new(DownloadControl::default());
        let worker_control = std::sync::Arc::clone(&control);
        let worker_destination = destination.clone();
        let (progress_tx, progress_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            download_with_control(
                &url,
                &worker_destination,
                None,
                &worker_control,
                |progress| {
                    let _ = progress_tx.send(progress.downloaded_bytes);
                },
            )
        });

        first_sent.recv_timeout(Duration::from_secs(3)).unwrap();
        loop {
            if progress_rx.recv_timeout(Duration::from_secs(3)).unwrap() > 0 {
                break;
            }
        }
        control.set_paused(true);
        continue_server.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        assert!(progress_rx.try_recv().is_err());

        control.set_paused(false);
        let result = worker.join().unwrap().unwrap();
        server.join().unwrap();
        assert_eq!(result.bytes, body.len() as u64);
        assert_eq!(fs::read(&destination).unwrap(), body);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cancel_during_paused_http_download_does_not_publish_destination() {
        let body = b"first-half-second-half";
        let (url, first_sent, continue_server, server) = serve_in_two_chunks(body);
        let root = test_directory("cancel-http");
        let destination = root.join("model.gguf");
        let control = std::sync::Arc::new(DownloadControl::default());
        let worker_control = std::sync::Arc::clone(&control);
        let worker_destination = destination.clone();
        let (progress_tx, progress_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            download_with_control(
                &url,
                &worker_destination,
                None,
                &worker_control,
                |progress| {
                    let _ = progress_tx.send(progress.downloaded_bytes);
                },
            )
        });

        first_sent.recv_timeout(Duration::from_secs(3)).unwrap();
        loop {
            if progress_rx.recv_timeout(Duration::from_secs(3)).unwrap() > 0 {
                break;
            }
        }
        control.set_paused(true);
        continue_server.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        control.cancel();

        assert!(worker.join().unwrap().is_err());
        server.join().unwrap();
        assert!(!destination.exists());
        assert!(destination.with_extension("part").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn downloads_from_local_http_server_and_verifies_checksum() {
        let body = b"local model payload";
        let (url, server) = serve_once(body);
        let root = test_directory("normal");
        let destination = root.join("model.gguf");
        let expected = format!("{:x}", Sha256::digest(body));

        let result = download(&url, &destination, Some(&expected)).unwrap();
        server.join().unwrap();

        assert_eq!(result.bytes, body.len() as u64);
        assert!(!result.resumed);
        assert_eq!(fs::read(&destination).unwrap(), body);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn resumes_partial_download_from_valid_content_range() {
        let body = b"complete-model-payload";
        let split = 8;
        let (url, server) = serve_once(body);
        let root = test_directory("resume");
        fs::create_dir_all(&root).unwrap();
        let destination = root.join("model.gguf");
        let temp = destination.with_extension("part");
        fs::write(&temp, &body[..split]).unwrap();
        let expected = format!("{:x}", Sha256::digest(body));

        let result = download(&url, &destination, Some(&expected)).unwrap();
        server.join().unwrap();

        assert!(result.resumed);
        assert_eq!(result.bytes, body.len() as u64);
        assert_eq!(fs::read(&destination).unwrap(), body);
        assert!(!temp.exists());
        let _ = fs::remove_dir_all(root);
    }

    fn serve_truncated_once(
        body: &'static [u8],
        sent_bytes: usize,
    ) -> (String, std::thread::JoinHandle<()>) {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            use std::io::Read as _;
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\\r\\n\\r\\n") {
                if stream.read(&mut byte).unwrap() == 0 {
                    break;
                }
                request.push(byte[0]);
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\\r\\nContent-Length: {}\\r\\nConnection: close\\r\\n\\r\\n",
                body.len()
            )
            .unwrap();
            stream
                .write_all(&body[..sent_bytes.min(body.len())])
                .unwrap();
            stream.flush().unwrap();
            // Dropping the connection before Content-Length bytes simulates a network interruption.
        });
        (format!("http://{address}/model.gguf"), handle)
    }

    #[test]
    fn resumes_after_interrupted_http_connection() {
        let body = b"network-interruption-resume-payload";
        let split = 11;
        let root = test_directory("network-recovery");
        let destination = root.join("model.gguf");
        let partial = destination.with_extension("part");

        let (interrupted_url, interrupted_server) = serve_truncated_once(body, split);
        let interrupted = download(&interrupted_url, &destination, None);
        interrupted_server.join().unwrap();
        assert!(interrupted.is_err());
        assert_eq!(fs::read(&partial).unwrap(), &body[..split]);
        assert!(!destination.exists());

        let (resume_url, resume_server) = serve_once(body);
        let resumed = download(&resume_url, &destination, None).unwrap();
        resume_server.join().unwrap();

        assert!(resumed.resumed);
        assert_eq!(resumed.bytes, body.len() as u64);
        assert_eq!(fs::read(&destination).unwrap(), body);
        assert!(!partial.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn removes_partial_file_when_checksum_does_not_match() {
        let body = b"corrupted-or-untrusted-payload";
        let (url, server) = serve_once(body);
        let root = test_directory("checksum");
        let destination = root.join("model.gguf");

        let result = download(&url, &destination, Some(&"0".repeat(64)));
        server.join().unwrap();

        assert!(result.is_err());
        assert!(!destination.exists());
        assert!(!destination.with_extension("part").exists());
        let _ = fs::remove_dir_all(root);
    }
}
