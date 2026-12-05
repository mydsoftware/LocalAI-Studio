use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelVariant {
    pub id: String,
    pub format: String,
    pub quantization: Option<String>,
    pub file_size: u64,
    pub estimated_ram: u64,
    pub estimated_vram: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelDescriptor {
    pub id: String,
    pub name: String,
    pub author: String,
    pub architecture: Option<String>,
    pub parameter_count: Option<u64>,
    pub context_length: Option<u64>,
    pub task: String,
    pub variants: Vec<ModelVariant>,
    pub downloads: Option<u64>,
    pub likes: Option<u64>,
    pub tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct HfModel {
    id: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    downloads: Option<u64>,
    #[serde(default)]
    likes: Option<u64>,
    #[serde(default)]
    pipeline_tag: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

fn task_name(tag: Option<&str>) -> String {
    match tag.unwrap_or_default() {
        "text-generation" => "تولید متن",
        "text2text-generation" => "تولید متن",
        "feature-extraction" => "Embedding",
        "image-text-to-text" => "چندوجهی",
        "automatic-speech-recognition" => "تشخیص گفتار",
        other if !other.is_empty() => other,
        _ => "عمومی",
    }
    .to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelFile {
    pub name: String,
    pub size_bytes: Option<u64>,
    pub format: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelDetails {
    pub id: String,
    pub author: Option<String>,
    pub pipeline_tag: Option<String>,
    pub downloads: Option<u64>,
    pub likes: Option<u64>,
    pub tags: Vec<String>,
    pub files: Vec<ModelFile>,
    pub card_data: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct HfModelFile {
    rfilename: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    lfs: Option<HfLfsInfo>,
}

#[derive(Debug, Deserialize)]
struct HfLfsInfo {
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct HfModelDetails {
    id: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    pipeline_tag: Option<String>,
    #[serde(default)]
    downloads: Option<u64>,
    #[serde(default)]
    likes: Option<u64>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    siblings: Vec<HfModelFile>,
    #[serde(default)]
    card_data: Option<serde_json::Value>,
}

fn validate_model_id(model_id: &str) -> Result<(), String> {
    let parts: Vec<&str> = model_id.split('/').collect();
    if parts.is_empty()
        || parts.len() > 2
        || parts.iter().any(|part| {
            part.is_empty()
                || *part == "."
                || *part == ".."
                || !part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
    {
        return Err("شناسه مدل Hugging Face معتبر نیست.".into());
    }
    Ok(())
}

fn file_format(name: &str) -> String {
    match name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "gguf" => "GGUF",
        "safetensors" => "Safetensors",
        "onnx" => "ONNX",
        "pt" | "pth" | "bin" => "PyTorch",
        _ => "Other",
    }
    .into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyzedVariant {
    pub file_name: String,
    pub format: String,
    pub quantization: Option<String>,
    pub file_size_bytes: Option<u64>,
    pub quantization_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelAnalysis {
    pub model_id: String,
    pub files_count: usize,
    pub total_size_bytes: Option<u64>,
    pub formats: Vec<String>,
    pub variants: Vec<AnalyzedVariant>,
    pub confidence: String,
    pub warnings: Vec<String>,
}

fn quantization_from_filename(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    let candidates = [
        "IQ1_S", "IQ2_XXS", "IQ2_XS", "IQ2_S", "IQ3_XXS", "IQ3_XS", "IQ3_S", "IQ3_M", "IQ4_XS",
        "IQ4_NL", "Q2_K", "Q3_K_S", "Q3_K_M", "Q3_K_L", "Q4_0", "Q4_1", "Q4_K_S", "Q4_K_M", "Q5_0",
        "Q5_1", "Q5_K_S", "Q5_K_M", "Q6_K", "Q8_0", "F16", "F32", "BF16",
    ];
    candidates
        .iter()
        .find(|candidate| upper.contains(**candidate))
        .map(|value| (*value).to_string())
}

pub fn analyze_model(details: &ModelDetails) -> ModelAnalysis {
    let mut formats = Vec::new();
    let mut variants = Vec::new();
    let mut total_size = Some(0_u64);
    let mut warnings = Vec::new();

    for file in &details.files {
        if !formats.contains(&file.format) {
            formats.push(file.format.clone());
        }
        total_size = match (total_size, file.size_bytes) {
            (Some(total), Some(size)) => Some(total.saturating_add(size)),
            _ => None,
        };
        if file.format == "GGUF" {
            let quantization = quantization_from_filename(&file.name);
            variants.push(AnalyzedVariant {
                file_name: file.name.clone(),
                format: file.format.clone(),
                quantization: quantization.clone(),
                file_size_bytes: file.size_bytes,
                quantization_source: quantization.as_ref().map(|_| "filename".into()),
            });
        }
    }

    if variants.is_empty() {
        warnings.push("در فایل‌های فهرست‌شده فایل GGUF پیدا نشد.".into());
    }
    if variants
        .iter()
        .any(|variant| variant.quantization.is_none())
    {
        warnings.push("Quantization بعضی فایل‌های GGUF از نام فایل قابل تشخیص نبود.".into());
    }
    if details.files.iter().any(|file| file.size_bytes.is_none()) {
        warnings.push("اندازه یک یا چند فایل توسط API ارائه نشده است؛ حجم کل نامشخص است.".into());
    }
    warnings.push(
        "Quantization فقط از نام فایل استخراج شده و از Header واقعی GGUF تأیید نشده است.".into(),
    );

    ModelAnalysis {
        model_id: details.id.clone(),
        files_count: details.files.len(),
        total_size_bytes: total_size,
        formats,
        variants,
        confidence: "metadata".into(),
        warnings,
    }
}

pub fn inspect_huggingface_model(model_id: &str) -> Result<ModelDetails, String> {
    validate_model_id(model_id)?;
    let mut url = reqwest::Url::parse("https://huggingface.co/api/models/")
        .map_err(|e| format!("ساخت نشانی Hugging Face ناموفق بود: {e}"))?;
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| "ساخت مسیر API ناموفق بود.".to_string())?;
        segments.pop_if_empty();
        for part in model_id.split('/') {
            segments.push(part);
        }
    }
    url.query_pairs_mut().append_pair("blobs", "true");

    let client = reqwest::blocking::Client::builder()
        .user_agent("LocalAI-Studio/1.0")
        .build()
        .map_err(|e| format!("ساخت کلاینت Hugging Face ناموفق بود: {e}"))?;
    let response = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("دریافت جزئیات مدل ناموفق بود: {e}"))?;
    let model: HfModelDetails = response
        .json()
        .map_err(|e| format!("پاسخ جزئیات مدل قابل خواندن نیست: {e}"))?;

    let files = model
        .siblings
        .into_iter()
        .map(|file| {
            let size_bytes = file.size.or_else(|| file.lfs.and_then(|lfs| lfs.size));
            ModelFile {
                format: file_format(&file.rfilename),
                name: file.rfilename,
                size_bytes,
            }
        })
        .collect();

    Ok(ModelDetails {
        id: model.id,
        author: model.author,
        pipeline_tag: model.pipeline_tag,
        downloads: model.downloads,
        likes: model.likes,
        tags: model.tags,
        files,
        card_data: model.card_data,
    })
}

pub fn search_huggingface(query: &str, limit: usize) -> Result<Vec<ModelDescriptor>, String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("LocalAI-Studio/1.0")
        .build()
        .map_err(|e| format!("ساخت کلاینت Hugging Face ناموفق بود: {e}"))?;
    let response = client
        .get("https://huggingface.co/api/models")
        .query(&[
            ("search", query),
            ("sort", "downloads"),
            ("direction", "-1"),
            ("limit", &limit.clamp(1, 50).to_string()),
        ])
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("دریافت مدل‌ها از Hugging Face ناموفق بود: {e}"))?;

    let items: Vec<HfModel> = response
        .json()
        .map_err(|e| format!("پاسخ Hugging Face قابل خواندن نیست: {e}"))?;

    Ok(items
        .into_iter()
        .map(|m| {
            let name = m.id.rsplit('/').next().unwrap_or(&m.id).to_string();
            let author = m
                .author
                .unwrap_or_else(|| m.id.split('/').next().unwrap_or("نامشخص").to_string());
            ModelDescriptor {
                id: m.id,
                name,
                author,
                architecture: None,
                parameter_count: None,
                context_length: None,
                task: task_name(m.pipeline_tag.as_deref()),
                variants: Vec::new(),
                downloads: m.downloads,
                likes: m.likes,
                tags: m.tags,
            }
        })
        .collect())
}

pub fn catalog() -> Vec<ModelDescriptor> {
    vec![
        ModelDescriptor {
            id: "Qwen/Qwen3-8B-GGUF".into(),
            name: "Qwen3 8B".into(),
            author: "Qwen".into(),
            architecture: Some("Qwen3".into()),
            parameter_count: Some(8_000_000_000),
            context_length: Some(32_768),
            task: "گفتگو و استدلال".into(),
            variants: vec![ModelVariant {
                id: "Q4_K_M".into(),
                format: "GGUF".into(),
                quantization: Some("Q4_K_M".into()),
                file_size: 5_000_000_000,
                estimated_ram: 7_000_000_000,
                estimated_vram: 5_500_000_000,
            }],
            downloads: None,
            likes: None,
            tags: vec!["gguf".into(), "text-generation".into()],
        },
        ModelDescriptor {
            id: "Qwen/Qwen2.5-Coder-7B-Instruct-GGUF".into(),
            name: "Qwen2.5 Coder 7B".into(),
            author: "Qwen".into(),
            architecture: Some("Qwen2.5".into()),
            parameter_count: Some(7_000_000_000),
            context_length: Some(32_768),
            task: "کدنویسی".into(),
            variants: vec![ModelVariant {
                id: "Q4_K_M".into(),
                format: "GGUF".into(),
                quantization: Some("Q4_K_M".into()),
                file_size: 4_700_000_000,
                estimated_ram: 6_500_000_000,
                estimated_vram: 5_100_000_000,
            }],
            downloads: None,
            likes: None,
            tags: vec!["gguf".into(), "coding".into()],
        },
    ]
}

#[cfg(test)]
mod api_tests {
    use super::*;

    #[test]
    fn accepts_common_huggingface_model_ids() {
        assert!(validate_model_id("Qwen/Qwen3-8B-GGUF").is_ok());
        assert!(validate_model_id("microsoft/Phi-3.5-mini").is_ok());
        assert!(validate_model_id("model-name").is_ok());
    }

    #[test]
    fn rejects_path_traversal_and_invalid_model_ids() {
        assert!(validate_model_id("../secret").is_err());
        assert!(validate_model_id("org/../secret").is_err());
        assert!(validate_model_id("org//model").is_err());
        assert!(validate_model_id("https://example.com/model").is_err());
        assert!(validate_model_id("org/model?revision=main").is_err());
    }

    #[test]
    fn classifies_supported_model_file_formats() {
        assert_eq!(file_format("model.Q4_K_M.gguf"), "GGUF");
        assert_eq!(file_format("model.safetensors"), "Safetensors");
        assert_eq!(file_format("model.onnx"), "ONNX");
        assert_eq!(file_format("pytorch_model.bin"), "PyTorch");
        assert_eq!(file_format("README.md"), "Other");
    }
}

#[cfg(test)]
mod analyzer_tests {
    use super::*;

    fn details(files: Vec<ModelFile>) -> ModelDetails {
        ModelDetails {
            id: "org/test-model".into(),
            author: Some("org".into()),
            pipeline_tag: Some("text-generation".into()),
            downloads: None,
            likes: None,
            tags: vec![],
            files,
            card_data: None,
        }
    }

    #[test]
    fn analyzes_gguf_variants_and_known_file_sizes() {
        let analysis = analyze_model(&details(vec![
            ModelFile {
                name: "model-Q4_K_M.gguf".into(),
                size_bytes: Some(100),
                format: "GGUF".into(),
            },
            ModelFile {
                name: "model-Q8_0.gguf".into(),
                size_bytes: Some(200),
                format: "GGUF".into(),
            },
            ModelFile {
                name: "README.md".into(),
                size_bytes: Some(10),
                format: "Other".into(),
            },
        ]));
        assert_eq!(analysis.files_count, 3);
        assert_eq!(analysis.total_size_bytes, Some(310));
        assert_eq!(analysis.variants.len(), 2);
        assert_eq!(analysis.variants[0].quantization.as_deref(), Some("Q4_K_M"));
        assert_eq!(
            analysis.variants[0].quantization_source.as_deref(),
            Some("filename")
        );
    }

    #[test]
    fn unknown_file_size_makes_total_size_unknown() {
        let analysis = analyze_model(&details(vec![ModelFile {
            name: "model.gguf".into(),
            size_bytes: None,
            format: "GGUF".into(),
        }]));
        assert_eq!(analysis.total_size_bytes, None);
        assert!(analysis
            .warnings
            .iter()
            .any(|warning| warning.contains("اندازه")));
    }

    #[test]
    fn does_not_claim_quantization_when_filename_has_no_known_marker() {
        let analysis = analyze_model(&details(vec![ModelFile {
            name: "weights.gguf".into(),
            size_bytes: Some(20),
            format: "GGUF".into(),
        }]));
        assert_eq!(analysis.variants[0].quantization, None);
        assert!(analysis
            .warnings
            .iter()
            .any(|warning| warning.contains("Header واقعی")));
    }
}
