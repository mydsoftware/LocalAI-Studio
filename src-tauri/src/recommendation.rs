use crate::hardware::HardwareProfile;
use crate::models::{ModelDescriptor, ModelVariant};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Recommendation {
    pub model_id: String,
    pub variant_id: String,
    pub runtime: String,
    pub backend: String,
    pub score: u8,
    pub confidence: String,
    pub compatibility: String,
    pub reasons: Vec<String>,
    pub warnings: Vec<String>,
}

/// Evidence-oriented recommendation. Missing measurements remain unknown;
/// file size and filename-derived quantization are never treated as RAM/VRAM usage.
#[derive(Debug, Clone, Serialize)]
pub struct RecommendationV2 {
    pub model_id: String,
    pub variant_id: String,
    pub runtime: String,
    pub backend: String,
    pub compatibility: String,
    pub hardware_fit: String,
    pub task_fit: String,
    pub runtime_support: String,
    pub confidence: String,
    pub evidence: Vec<String>,
    pub unknowns: Vec<String>,
    pub warnings: Vec<String>,
}

fn normalized(value: &str) -> String {
    value.trim().to_ascii_lowercase().replace('_', "-")
}

fn task_matches(model: &ModelDescriptor, requested_task: Option<&str>) -> Option<bool> {
    let requested = requested_task.filter(|value| !value.trim().is_empty())?;
    let requested = normalized(requested);
    let task = normalized(&model.task);
    let tags: Vec<String> = model.tags.iter().map(|tag| normalized(tag)).collect();
    Some(task == requested || task.contains(&requested) || tags.iter().any(|tag| tag == &requested))
}

pub fn recommend_v2(
    hw: &HardwareProfile,
    model: &ModelDescriptor,
    variant: &ModelVariant,
    requested_task: Option<&str>,
) -> RecommendationV2 {
    let is_gguf = variant.format.eq_ignore_ascii_case("GGUF");
    let mut evidence = Vec::new();
    let mut unknowns = Vec::new();
    let mut warnings = Vec::new();

    let runtime_support = if is_gguf {
        evidence.push("فرمت GGUF با مسیر llama.cpp در نسخه فعلی پروژه هم‌خوان است.".to_string());
        "Supported"
    } else {
        warnings.push(
            "فرمت این Variant در Runtime اصلی فعلی (llama.cpp) پشتیبانی‌شده اعلام نمی‌شود.".into(),
        );
        "Unsupported"
    };

    // ModelVariant.estimated_ram/estimated_vram are legacy catalog estimates,
    // not measured requirements. Deliberately do not use them for fit decisions.
    let hardware_fit = if variant.estimated_ram > 0 || variant.estimated_vram > 0 {
        unknowns.push("نیاز واقعی RAM/VRAM از Header مدل و تنظیمات Context استخراج نشده است؛ تخمین‌های قدیمی کاتالوگ نادیده گرفته شدند.".into());
        "Unknown"
    } else {
        unknowns.push("نیاز واقعی حافظه مدل و KV Cache هنوز اندازه‌گیری نشده است.".into());
        "Unknown"
    };

    if hw.available_ram_bytes > 0 {
        evidence.push(format!(
            "RAM آزاد گزارش‌شده سیستم: {} بایت؛ این مقدار به‌تنهایی نیاز حافظه مدل را مشخص نمی‌کند.",
            hw.available_ram_bytes
        ));
    } else {
        unknowns.push("RAM آزاد سیستم در دسترس نیست.".into());
    }

    let backend = if is_gguf {
        if hw.accelerators.iter().any(|item| item == "CUDA") {
            "CUDA"
        } else if hw.accelerators.iter().any(|item| item == "Metal") {
            "Metal"
        } else if hw.accelerators.iter().any(|item| item == "Vulkan") {
            "Vulkan"
        } else {
            "CPU"
        }
    } else {
        "CPU"
    }
    .to_string();

    if backend != "CPU" {
        warnings.push(format!(
            "شتاب‌دهنده {backend} روی سیستم شناسایی شده؛ پشتیبانی آن در باینری Runtime نصب‌شده هنوز تأیید نشده است."
        ));
        unknowns.push("قابلیت Backend در باینری واقعی llama.cpp بررسی نشده است.".into());
    } else {
        evidence.push("CPU به‌عنوان مسیر پایه و جایگزین در دسترس است.".into());
    }

    let task_fit = match task_matches(model, requested_task) {
        Some(true) => {
            evidence.push(format!(
                "وظیفه مدل ({}) با وظیفه درخواستی تطبیق متنی دارد.",
                model.task
            ));
            "Match"
        }
        Some(false) => {
            warnings.push(format!(
                "وظیفه اعلام‌شده مدل ({}) با درخواست ({}) تطبیق متنی ندارد.",
                model.task,
                requested_task.unwrap_or_default()
            ));
            "Mismatch"
        }
        None => {
            unknowns.push("وظیفه موردنیاز کاربر مشخص نشده؛ تناسب وظیفه قابل ارزیابی نیست.".into());
            "Unknown"
        }
    };

    if let Some(size) = (variant.file_size > 0).then_some(variant.file_size) {
        evidence.push(format!(
            "حجم دانلود اعلام‌شده: {size} بایت؛ این عدد معادل RAM/VRAM موردنیاز نیست."
        ));
    } else {
        unknowns.push("حجم دانلود Variant مشخص نیست.".into());
    }
    if variant.quantization.is_some() {
        unknowns.push(
            "Quantization فعلی ممکن است از نام فایل آمده باشد و با Header باینری تأیید نشده است."
                .into(),
        );
    }
    if model.context_length.is_none() {
        unknowns.push("Context Length مدل مشخص نیست.".into());
    }

    warnings.push(
        "هیچ امتیاز سرعت، کیفیت یا احتمال اجرای موفق بدون Benchmark و تحلیل باینری تولید نشده است."
            .into(),
    );
    let compatibility = if runtime_support == "Unsupported" {
        "Unsupported"
    } else {
        "Unknown"
    };

    RecommendationV2 {
        model_id: model.id.clone(),
        variant_id: variant.id.clone(),
        runtime: "llama.cpp".into(),
        backend,
        compatibility: compatibility.into(),
        hardware_fit: hardware_fit.into(),
        task_fit: task_fit.into(),
        runtime_support: runtime_support.into(),
        confidence: "low".into(),
        evidence,
        unknowns,
        warnings,
    }
}

// Backward-compatible legacy response. New decisions should use recommend_v2.
pub fn recommend(
    hw: &HardwareProfile,
    model: &ModelDescriptor,
    variant: &ModelVariant,
) -> Recommendation {
    let v2 = recommend_v2(hw, model, variant, None);
    Recommendation {
        model_id: v2.model_id,
        variant_id: v2.variant_id,
        runtime: v2.runtime,
        backend: v2.backend,
        score: 0,
        confidence: "low".into(),
        compatibility: v2.compatibility,
        reasons: v2.evidence,
        warnings: v2.warnings.into_iter().chain(v2.unknowns).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::{GpuInfo, HardwareProfile};

    fn hardware(ram: u64, vram: u64, accelerators: Vec<&str>) -> HardwareProfile {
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
            ram_bytes: ram,
            available_ram_bytes: ram,
            gpus: if vram > 0 {
                vec![GpuInfo {
                    name: "test gpu".into(),
                    vendor: "test".into(),
                    vram_bytes: vram,
                    driver: None,
                }]
            } else {
                vec![]
            },
            accelerators: accelerators.into_iter().map(str::to_string).collect(),
        }
    }

    fn model(
        format: &str,
        file_size: u64,
        estimated_ram: u64,
        estimated_vram: u64,
    ) -> (ModelDescriptor, ModelVariant) {
        let model = ModelDescriptor {
            id: "org/test".into(),
            name: "test".into(),
            author: "org".into(),
            architecture: None,
            parameter_count: None,
            context_length: None,
            task: "coding".into(),
            variants: vec![],
            downloads: None,
            likes: None,
            tags: vec!["coding".into()],
        };
        let variant = ModelVariant {
            id: "variant".into(),
            format: format.into(),
            quantization: Some("Q4_K_M".into()),
            file_size,
            estimated_ram,
            estimated_vram,
        };
        (model, variant)
    }

    #[test]
    fn memory_fit_stays_unknown_even_when_legacy_estimates_exist() {
        let (model, variant) = model("GGUF", 5_000_000_000, 7_000_000_000, 5_000_000_000);
        let rec = recommend_v2(
            &hardware(32_000_000_000, 12_000_000_000, vec!["CUDA"]),
            &model,
            &variant,
            None,
        );
        assert_eq!(rec.hardware_fit, "Unknown");
        assert_eq!(rec.compatibility, "Unknown");
        assert_eq!(rec.confidence, "low");
        assert!(rec
            .unknowns
            .iter()
            .any(|item| item.contains("تخمین‌های قدیمی")));
    }

    #[test]
    fn file_size_is_evidence_not_a_memory_estimate() {
        let (model, variant) = model("GGUF", 1234, 0, 0);
        let rec = recommend_v2(
            &hardware(8_000_000_000, 0, vec!["CPU"]),
            &model,
            &variant,
            None,
        );
        assert!(rec.evidence.iter().any(|item| item.contains("1234 بایت")));
        assert!(rec
            .evidence
            .iter()
            .any(|item| item.contains("معادل RAM/VRAM")));
        assert_eq!(rec.hardware_fit, "Unknown");
    }

    #[test]
    fn task_fit_uses_requested_task_and_model_tags() {
        let (model, variant) = model("GGUF", 100, 0, 0);
        let rec = recommend_v2(
            &hardware(8_000_000_000, 0, vec!["CPU"]),
            &model,
            &variant,
            Some("coding"),
        );
        assert_eq!(rec.task_fit, "Match");
    }

    #[test]
    fn unknown_requested_task_is_not_assumed_to_match() {
        let (model, variant) = model("GGUF", 100, 0, 0);
        let rec = recommend_v2(
            &hardware(8_000_000_000, 0, vec!["CPU"]),
            &model,
            &variant,
            None,
        );
        assert_eq!(rec.task_fit, "Unknown");
    }

    #[test]
    fn non_gguf_is_not_claimed_as_supported_by_llama_cpp() {
        let (model, variant) = model("Safetensors", 100, 0, 0);
        let rec = recommend_v2(
            &hardware(64_000_000_000, 24_000_000_000, vec!["CUDA"]),
            &model,
            &variant,
            None,
        );
        assert_eq!(rec.runtime_support, "Unsupported");
        assert_eq!(rec.compatibility, "Unsupported");
    }

    #[test]
    fn detected_gpu_does_not_claim_runtime_backend_support() {
        let (model, variant) = model("GGUF", 100, 0, 0);
        let rec = recommend_v2(
            &hardware(64_000_000_000, 24_000_000_000, vec!["CUDA"]),
            &model,
            &variant,
            None,
        );
        assert_eq!(rec.backend, "CUDA");
        assert!(rec
            .unknowns
            .iter()
            .any(|item| item.contains("باینری واقعی")));
    }

    #[test]
    fn low_mid_high_hardware_do_not_change_unknown_memory_into_fake_scores() {
        let (model, variant) = model("GGUF", 100, 9_000_000_000, 8_000_000_000);
        for hw in [
            hardware(4_000_000_000, 0, vec!["CPU"]),
            hardware(16_000_000_000, 8_000_000_000, vec!["CUDA"]),
            hardware(128_000_000_000, 48_000_000_000, vec!["CUDA"]),
        ] {
            let rec = recommend_v2(&hw, &model, &variant, Some("coding"));
            assert_eq!(rec.hardware_fit, "Unknown");
            assert_eq!(rec.compatibility, "Unknown");
            assert_eq!(rec.task_fit, "Match");
        }
    }
}
