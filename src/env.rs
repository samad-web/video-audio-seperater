use std::collections::HashMap;
use std::env;
use std::error::Error;
use std::fmt;
use std::fs;
use std::path::Path;

const DEFAULT_STT_MODEL: &str = "saaras:v4";
const DEFAULT_LLM_MODEL: &str = "sarvam-105b";
const DEFAULT_LANGUAGE: &str = "unknown";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SarvamConfig {
    pub api_key: String,
    pub stt_model: String,
    pub llm_model: String,
    pub language_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvError(pub String);

impl fmt::Display for EnvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for EnvError {}

fn strip_inline_comment(val: &str) -> &str {
    let bytes = val.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            return val[..i].trim_end();
        }
    }
    val
}

fn unquote_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(after_open) = trimmed.strip_prefix('"') {
        let mut out = String::with_capacity(after_open.len());
        let mut chars = after_open.chars();
        while let Some(c) = chars.next() {
            if c == '"' {
                return out;
            }
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        trimmed.to_string()
    } else if let Some(after_open) = trimmed.strip_prefix('\'') {
        if let Some((inner, _)) = after_open.split_once('\'') {
            inner.to_string()
        } else {
            trimmed.to_string()
        }
    } else {
        strip_inline_comment(trimmed).to_string()
    }
}

pub fn parse_dotenv(content: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let clean = content.strip_prefix('\u{feff}').unwrap_or(content);
    for raw_line in clean.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        map.insert(key.to_string(), unquote_value(val));
    }
    map
}

fn read_env_file(path: &Path) -> HashMap<String, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse_dotenv(&text),
        Err(_) => HashMap::new(),
    }
}

fn resolve_var(name: &str, cwd_map: &HashMap<String, String>, exe_map: &HashMap<String, String>) -> Option<String> {
    if let Ok(v) = env::var(name) {
        let trimmed = v.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    if let Some(v) = cwd_map.get(name) {
        let trimmed = v.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    if let Some(v) = exe_map.get(name) {
        let trimmed = v.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

pub fn load_sarvam_config_from(
    cwd_env_path: &Path,
    exe_env_path: Option<&Path>,
    lang_override: Option<&str>,
) -> Result<SarvamConfig, EnvError> {
    let cwd_map = read_env_file(cwd_env_path);
    let exe_map = exe_env_path.map(read_env_file).unwrap_or_default();

    let api_key = resolve_var("SARVAM_API_KEY", &cwd_map, &exe_map).ok_or_else(|| {
        EnvError(
            "SARVAM_API_KEY is missing or empty. Set it in .env or as an environment variable."
                .to_string(),
        )
    })?;
    if api_key == "your_sarvam_api_key_here" {
        return Err(EnvError(
            "SARVAM_API_KEY in .env is still the placeholder. Paste your real Sarvam API key."
                .to_string(),
        ));
    }

    let stt_model =
        resolve_var("SARVAM_STT_MODEL", &cwd_map, &exe_map).unwrap_or_else(|| DEFAULT_STT_MODEL.to_string());
    let llm_model =
        resolve_var("SARVAM_LLM_MODEL", &cwd_map, &exe_map).unwrap_or_else(|| DEFAULT_LLM_MODEL.to_string());
    let language_code = lang_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| resolve_var("SARVAM_LANGUAGE", &cwd_map, &exe_map))
        .unwrap_or_else(|| DEFAULT_LANGUAGE.to_string());

    Ok(SarvamConfig {
        api_key,
        stt_model,
        llm_model,
        language_code,
    })
}

pub fn load_sarvam_config(lang_override: Option<&str>) -> Result<SarvamConfig, EnvError> {
    let exe_env = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(".env")));
    load_sarvam_config_from(Path::new(".env"), exe_env.as_deref(), lang_override)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_env_file(name: &str, content: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("vasplit_env_{nanos}_{name}.env"));
        fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn test_sarvam_ac1_parse_dotenv_quotes_comments_and_bom() {
        let raw = "\u{feff}# comment\n\nexport SARVAM_API_KEY=\"sk_test_123\" # inline\nSARVAM_LANGUAGE='hi-IN'\nEMPTY=\n";
        let map = parse_dotenv(raw);
        assert_eq!(map.get("SARVAM_API_KEY").unwrap(), "sk_test_123");
        assert_eq!(map.get("SARVAM_LANGUAGE").unwrap(), "hi-IN");
        assert_eq!(map.get("EMPTY").unwrap(), "");
    }

    #[test]
    fn test_sarvam_ac1_load_config_and_missing_key_error() {
        let valid = temp_env_file(
            "valid",
            "SARVAM_API_KEY=test_key_value_only\nSARVAM_LLM_MODEL=sarvam-105b\n",
        );
        // Only run test cleanly if SARVAM_API_KEY isn't set in ambient OS env
        if env::var("SARVAM_API_KEY").is_err() {
            let cfg = load_sarvam_config_from(&valid, None, Some("en-IN")).unwrap();
            assert_eq!(cfg.api_key, "test_key_value_only");
            assert_eq!(cfg.stt_model, "saaras:v4");
            assert_eq!(cfg.llm_model, "sarvam-105b");
            assert_eq!(cfg.language_code, "en-IN");

            let empty = temp_env_file("empty", "SARVAM_API_KEY=\n");
            let err = load_sarvam_config_from(&empty, None, None).unwrap_err();
            assert!(err.0.contains("SARVAM_API_KEY"));
            let _ = fs::remove_file(&empty);

            let placeholder = temp_env_file("ph", "SARVAM_API_KEY=your_sarvam_api_key_here\n");
            let err2 = load_sarvam_config_from(&placeholder, None, None).unwrap_err();
            assert!(err2.0.contains("placeholder"));
            let _ = fs::remove_file(&placeholder);
        }
        let _ = fs::remove_file(&valid);
    }
}
