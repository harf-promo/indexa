use anyhow::{bail, Result};
use indexa_parsers::registry::{Registry, SupportedFormat};
use indexa_parsers::types::Support;

fn formats_for_level(level: Option<&str>) -> Result<Vec<SupportedFormat>> {
    let mut formats = Registry::new().supported_formats();
    if let Some(level) = level {
        let supported = [
            Support::Full,
            Support::Metadata,
            Support::Stub,
            Support::TextFallback,
        ]
        .map(|support| support.as_str());
        let normalized = level.to_ascii_lowercase();
        if !supported.contains(&normalized.as_str()) {
            bail!(
                "Invalid support level {level:?}. Supported levels: {}",
                supported.join(", ")
            );
        }
        formats.retain(|format| format.support_level == normalized);
    }
    Ok(formats)
}

/// `indexa formats` — list the file formats Indexa understands and at what level, so the
/// "understands every file" claim is queryable instead of asserted.
pub(crate) async fn cmd_formats(json: bool, level: Option<String>) -> Result<()> {
    let formats = formats_for_level(level.as_deref())?;

    if json {
        let arr: Vec<serde_json::Value> = formats
            .iter()
            .map(|f| {
                serde_json::json!({
                    "extension": f.extension,
                    "support_level": f.support_level,
                    "mime": f.mime,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&arr)?);
        return Ok(());
    }

    println!("Indexa understands these file formats:\n");
    println!("  {:<14} {:<13} MIME", "EXTENSION", "SUPPORT");
    println!("  {}", "─".repeat(58));
    for f in &formats {
        let ext = if f.extension.starts_with('(') {
            f.extension.clone()
        } else {
            format!(".{}", f.extension)
        };
        println!(
            "  {:<14} {:<13} {}",
            ext,
            f.support_level,
            f.mime.as_deref().unwrap_or("—")
        );
    }
    println!(
        "\n{} formats. full = text extracted · metadata = listing/EXIF only · \
         stub = recognised, not extracted · textfallback = sniffed as text.",
        formats.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unknown_level_reports_supported_levels() {
        let err = cmd_formats(true, Some("MetaDataa".into()))
            .await
            .expect_err("an unknown support level must fail");

        assert_eq!(
            err.to_string(),
            "Invalid support level \"MetaDataa\". Supported levels: full, metadata, stub, textfallback"
        );
    }

    #[test]
    fn supported_levels_are_case_insensitive() {
        for (input, expected) in [
            ("FuLl", "full"),
            ("MetaData", "metadata"),
            ("StUb", "stub"),
            ("TextFallback", "textfallback"),
        ] {
            let formats = formats_for_level(Some(input)).unwrap();
            assert!(!formats.is_empty());
            assert!(formats
                .iter()
                .all(|format| format.support_level == expected));
        }
    }
}
