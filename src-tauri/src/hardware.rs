use serde::Serialize;
use std::process::Command;
use sysinfo::System;

#[derive(Debug, Clone, Serialize)]
pub struct HardwareProfile {
    pub os: String,
    pub os_version: String,
    pub architecture: String,
    pub cpu: String,
    pub cpu_vendor: String,
    pub cpu_frequency_mhz: u64,
    pub cpu_instruction_sets: Vec<String>,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub ram_bytes: u64,
    pub available_ram_bytes: u64,
    pub gpus: Vec<GpuInfo>,
    pub accelerators: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: String,
    /// Zero means unknown or not separately reportable (for example unified memory).
    pub vram_bytes: u64,
    pub driver: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HardwareCapabilities {
    pub available_backends: Vec<String>,
    pub preferred_backend: String,
    pub supports_gpu_acceleration: bool,
    pub recommended_memory_budget_bytes: u64,
    pub gpu_memory_budget_bytes: Option<u64>,
    pub cpu_instruction_sets: Vec<String>,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub confidence: String,
    pub limitations: Vec<String>,
}

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn detect_cpu_instruction_sets() -> Vec<String> {
    let mut features = Vec::new();
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if std::is_x86_feature_detected!("sse2") {
            features.push("SSE2".into());
        }
        if std::is_x86_feature_detected!("sse4.2") {
            features.push("SSE4.2".into());
        }
        if std::is_x86_feature_detected!("avx") {
            features.push("AVX".into());
        }
        if std::is_x86_feature_detected!("avx2") {
            features.push("AVX2".into());
        }
        if std::is_x86_feature_detected!("fma") {
            features.push("FMA".into());
        }
        if std::is_x86_feature_detected!("avx512f") {
            features.push("AVX-512F".into());
        }
        if std::is_x86_feature_detected!("bmi2") {
            features.push("BMI2".into());
        }
    }
    #[cfg(target_arch = "aarch64")]
    features.push("NEON".into());
    features
}

fn parse_nvidia_output(text: &str) -> Vec<GpuInfo> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, ',').map(str::trim);
            let name = parts.next()?.trim_matches('"');
            let mib = parts.next()?.parse::<u64>().ok()?;
            let driver = parts
                .next()
                .map(|value| value.trim_matches('"').to_string());
            if name.is_empty() {
                return None;
            }
            Some(GpuInfo {
                name: name.to_string(),
                vendor: "NVIDIA".into(),
                vram_bytes: mib.saturating_mul(1024 * 1024),
                driver: driver.filter(|value| !value.is_empty()),
            })
        })
        .collect()
}
fn detect_nvidia() -> Vec<GpuInfo> {
    command_output(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ],
    )
    .as_deref()
    .map(parse_nvidia_output)
    .unwrap_or_default()
}

fn detect_apple_gpu() -> Vec<GpuInfo> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let Some(text) = command_output("system_profiler", &["SPDisplaysDataType"]) else {
        return Vec::new();
    };
    let name = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("Chipset Model:"))
        .map(str::trim)
        .unwrap_or("Apple GPU");
    vec![GpuInfo {
        name: name.to_string(),
        vendor: "Apple".into(),
        vram_bytes: 0,
        driver: None,
    }]
}

fn detected_accelerators(has_nvidia: bool, has_apple_gpu: bool, has_vulkan: bool) -> Vec<String> {
    let mut accelerators = Vec::new();
    if has_nvidia {
        accelerators.push("CUDA".into());
    }
    if cfg!(target_os = "macos") && has_apple_gpu {
        accelerators.push("Metal".into());
    }
    if has_vulkan {
        accelerators.push("Vulkan".into());
    }
    accelerators.push("CPU".into());
    accelerators
}

pub fn capabilities(profile: &HardwareProfile) -> HardwareCapabilities {
    let mut available_backends = vec!["CPU".to_string()];
    for backend in ["CUDA", "Metal", "Vulkan"] {
        if profile.accelerators.iter().any(|item| item == backend) {
            available_backends.push(backend.to_string());
        }
    }
    let preferred_backend = ["CUDA", "Metal", "Vulkan"]
        .into_iter()
        .find(|backend| available_backends.iter().any(|item| item == backend))
        .unwrap_or("CPU")
        .to_string();

    let gpu_memory_budget_bytes = profile
        .gpus
        .iter()
        .filter(|gpu| gpu.vram_bytes > 0)
        .map(|gpu| gpu.vram_bytes)
        .max()
        .map(|bytes| bytes.saturating_mul(85) / 100);

    let mut limitations = Vec::new();
    if profile.gpus.is_empty() {
        limitations.push("GPU شناسایی نشد؛ این موضوع نبود قطعی GPU را ثابت نمی‌کند.".into());
    }
    if profile.gpus.iter().any(|gpu| gpu.vram_bytes == 0) {
        limitations
            .push("حافظه اختصاصی برخی GPUها قابل گزارش نبود؛ ممکن است حافظه یکپارچه باشد.".into());
    }
    limitations.push("پشتیبانی Backend در فایل اجرایی Runtime جداگانه باید بررسی شود.".into());
    limitations
        .push("حداکثر اندازه مدل و سرعت اجرا بدون تحلیل فایل مدل و Benchmark تعیین نمی‌شود.".into());

    let has_gpu_memory_data = gpu_memory_budget_bytes.is_some();
    HardwareCapabilities {
        available_backends,
        preferred_backend,
        supports_gpu_acceleration: profile
            .accelerators
            .iter()
            .any(|item| ["CUDA", "Metal", "Vulkan"].contains(&item.as_str())),
        recommended_memory_budget_bytes: profile.available_ram_bytes.saturating_mul(80) / 100,
        gpu_memory_budget_bytes,
        cpu_instruction_sets: profile.cpu_instruction_sets.clone(),
        physical_cores: profile.physical_cores,
        logical_cores: profile.logical_cores,
        confidence: if has_gpu_memory_data && !profile.cpu_instruction_sets.is_empty() {
            "medium".into()
        } else {
            "low".into()
        },
        limitations,
    }
}

pub fn scan() -> HardwareProfile {
    let mut system = System::new_all();
    system.refresh_all();
    let first_cpu = system.cpus().first();
    let cpu = first_cpu
        .map(|c| c.brand().trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "نامشخص".into());
    let cpu_vendor = first_cpu
        .map(|c| c.vendor_id().trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "نامشخص".into());
    let cpu_frequency_mhz = first_cpu.map(|c| c.frequency()).unwrap_or(0);
    let mut gpus = detect_nvidia();
    if gpus.is_empty() {
        gpus = detect_apple_gpu();
    }
    let vulkan_program = if cfg!(target_os = "windows") {
        "vulkaninfo.exe"
    } else {
        "vulkaninfo"
    };
    let has_vulkan = command_output(vulkan_program, &["--summary"]).is_some();
    let accelerators = detected_accelerators(
        gpus.iter().any(|gpu| gpu.vendor == "NVIDIA"),
        gpus.iter().any(|gpu| gpu.vendor == "Apple"),
        has_vulkan,
    );
    HardwareProfile {
        os: System::name().unwrap_or_else(|| "نامشخص".into()),
        os_version: System::os_version().unwrap_or_else(|| "نامشخص".into()),
        architecture: std::env::consts::ARCH.into(),
        cpu,
        cpu_vendor,
        cpu_frequency_mhz,
        cpu_instruction_sets: detect_cpu_instruction_sets(),
        physical_cores: system.physical_core_count().unwrap_or(0),
        logical_cores: system.cpus().len(),
        ram_bytes: system.total_memory(),
        available_ram_bytes: system.available_memory(),
        gpus,
        accelerators,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> HardwareProfile {
        HardwareProfile {
            os: "test".into(),
            os_version: "test".into(),
            architecture: "x86_64".into(),
            cpu: "test cpu".into(),
            cpu_vendor: "test".into(),
            cpu_frequency_mhz: 0,
            cpu_instruction_sets: vec!["AVX2".into()],
            physical_cores: 4,
            logical_cores: 8,
            ram_bytes: 16 * 1024 * 1024 * 1024,
            available_ram_bytes: 8 * 1024 * 1024 * 1024,
            gpus: vec![GpuInfo {
                name: "test gpu".into(),
                vendor: "NVIDIA".into(),
                vram_bytes: 8 * 1024 * 1024 * 1024,
                driver: Some("test".into()),
            }],
            accelerators: vec!["CUDA".into(), "CPU".into()],
        }
    }

    #[test]
    fn parses_multiple_nvidia_gpus_and_converts_memory_to_bytes() {
        let gpus = parse_nvidia_output(
            "NVIDIA GeForce RTX 4090, 24564, 555.12\nNVIDIA A10, 23028, 550.54",
        );
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].name, "NVIDIA GeForce RTX 4090");
        assert_eq!(gpus[0].vram_bytes, 24564 * 1024 * 1024);
        assert_eq!(gpus[1].driver.as_deref(), Some("550.54"));
    }

    #[test]
    fn ignores_malformed_nvidia_rows_without_panicking() {
        assert!(parse_nvidia_output("bad row\nGPU,not-a-number,driver\n,1024,driver").is_empty());
    }

    #[test]
    fn reports_only_confirmed_accelerators_and_always_cpu() {
        assert_eq!(
            detected_accelerators(true, false, false),
            vec!["CUDA", "CPU"]
        );
    }

    #[test]
    fn cpu_is_the_fallback_when_no_gpu_backend_is_detected() {
        assert_eq!(detected_accelerators(false, false, false), vec!["CPU"]);
    }

    #[test]
    fn capabilities_use_conservative_memory_budgets() {
        let caps = capabilities(&profile());
        assert_eq!(
            caps.recommended_memory_budget_bytes,
            8 * 1024 * 1024 * 1024 * 80 / 100
        );
        assert_eq!(
            caps.gpu_memory_budget_bytes,
            Some(8 * 1024 * 1024 * 1024 * 85 / 100)
        );
        assert_eq!(caps.preferred_backend, "CUDA");
        assert!(caps.supports_gpu_acceleration);
    }

    #[test]
    fn capabilities_do_not_invent_vram_or_model_parameter_limits() {
        let mut hw = profile();
        hw.gpus[0].vram_bytes = 0;
        hw.accelerators = vec!["CPU".into()];
        let caps = capabilities(&hw);
        assert_eq!(caps.gpu_memory_budget_bytes, None);
        assert_eq!(caps.preferred_backend, "CPU");
        assert!(!caps.supports_gpu_acceleration);
    }

    #[test]
    fn capabilities_always_keep_cpu_as_fallback() {
        let mut hw = profile();
        hw.accelerators.clear();
        let caps = capabilities(&hw);
        assert_eq!(
            caps.available_backends.first().map(String::as_str),
            Some("CPU")
        );
    }
}
