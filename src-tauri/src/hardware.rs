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
    pub vram_bytes: u64,
    pub driver: Option<String>,
}

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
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
    let text = command_output(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ],
    );
    text.as_deref().map(parse_nvidia_output).unwrap_or_default()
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
        // حافظه GPU یکپارچه جداگانه گزارش نمی‌شود؛ صفر به معنی نامشخص است.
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

    // وجود ابزار به‌تنهایی کافی نیست؛ فقط در صورت اجرای موفق، Vulkan گزارش می‌شود.
    let has_vulkan = command_output(
        if cfg!(target_os = "windows") {
            "vulkaninfo.exe"
        } else {
            "vulkaninfo"
        },
        &["--summary"],
    )
    .is_some();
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
        let gpus = parse_nvidia_output("bad row\nGPU,not-a-number,driver\n,1024,driver");
        assert!(gpus.is_empty());
    }

    #[test]
    fn reports_only_confirmed_accelerators_and_always_cpu() {
        let accelerators = detected_accelerators(true, false, false);
        assert_eq!(accelerators, vec!["CUDA", "CPU"]);
    }

    #[test]
    fn cpu_is_the_fallback_when_no_gpu_backend_is_detected() {
        assert_eq!(detected_accelerators(false, false, false), vec!["CPU"]);
    }
}
