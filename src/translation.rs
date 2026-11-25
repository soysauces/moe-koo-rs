use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};

use crate::api_cache::ApiCache;

const GOOGLE_URL: &str = "https://translate.googleapis.com/translate_a/single";
const MYMEMORY_URL: &str = "https://api.mymemory.translated.net/get";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TranslationLine {
    pub text: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationResult {
    pub lines: Vec<TranslationLine>,
    pub source_language: String,
    pub target_language: String,
}

pub struct Translator {
    http: Client,
    cache: Option<ApiCache>,
}

impl Translator {
    pub fn new(proxy: Option<&str>, cache_dir: &Path) -> Result<Self> {
        let mut builder = Client::builder()
            .user_agent(concat!("moe-koo-rs/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(25));
        if let Some(proxy) = proxy {
            builder = builder.proxy(reqwest::Proxy::all(proxy).context("代理地址无效")?);
        }
        Ok(Self {
            http: builder.build().context("初始化翻译客户端失败")?,
            cache: Some(ApiCache::open_permanent(
                &cache_dir.join("translation-cache.db"),
            )?),
        })
    }

    pub fn translate_with_refresh(
        &self,
        texts: &[String],
        target_language: &str,
        refresh: bool,
    ) -> Result<TranslationResult> {
        if texts.len() > 2_000 {
            anyhow::bail!("单次最多翻译 2000 条字幕");
        }
        if texts.iter().any(|text| text.len() > 64 * 1024) {
            anyhow::bail!("单条字幕过长，无法翻译");
        }
        let target_language = normalize_target(target_language)?;
        let source_language = detect_language(texts.iter().map(String::as_str));
        if source_language == target_language {
            return Ok(TranslationResult {
                lines: texts
                    .iter()
                    .map(|text| TranslationLine {
                        text: text.clone(),
                        error: None,
                    })
                    .collect(),
                source_language: source_language.to_string(),
                target_language: target_language.to_string(),
            });
        }

        let http = Arc::new(self.http.clone());
        let cache = self.cache.as_ref();
        let target = target_language.to_string();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let translated = std::sync::Mutex::new(vec![None; texts.len()]);
        std::thread::scope(|scope| {
            for _ in 0..4.min(texts.len().max(1)) {
                let http = Arc::clone(&http);
                let cache = cache.clone();
                let target = target.clone();
                let next = &next;
                let translated = &translated;
                scope.spawn(move || {
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(text) = texts.get(index) else {
                            return;
                        };
                        let line = if is_han_only(text) && target == "zh-CN" {
                            TranslationLine {
                                text: text.clone(),
                                error: None,
                            }
                        } else {
                            let detected = detect_language([text.as_str()]);
                            let source = if detected == "en" {
                                source_language
                            } else {
                                detected
                            };
                            let key = translation_key(source, &target, text);
                            let fetch = || translate_one(&http, source, &target, text);
                            let result = match cache {
                                Some(cache) if refresh => cache.refresh_permanent(&key, || {
                                    fetch().map(|text| TranslationLine { text, error: None })
                                }),
                                Some(cache) => cache.fetch_permanent(&key, || {
                                    fetch().map(|text| TranslationLine { text, error: None })
                                }),
                                None => fetch().map(|text| TranslationLine { text, error: None }),
                            };
                            match result {
                                Ok(line) => line,
                                Err(error) => TranslationLine {
                                    text: text.clone(),
                                    error: Some(error.to_string()),
                                },
                            }
                        };
                        if let Ok(mut translated) = translated.lock() {
                            translated[index] = Some(line);
                        }
                    }
                });
            }
        });
        let mut translated = translated
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lines = texts
            .iter()
            .zip(translated.drain(..))
            .map(|(original, line)| {
                line.unwrap_or_else(|| TranslationLine {
                    text: original.clone(),
                    error: Some("翻译线程异常，已保留原文".to_string()),
                })
            })
            .collect();

        Ok(TranslationResult {
            lines,
            source_language: source_language.to_string(),
            target_language: target_language.to_string(),
        })
    }
}

fn normalize_target(target: &str) -> Result<&str> {
    match target {
        "zh-CN" | "zh-TW" | "en" | "ja" | "ko" | "fr" | "de" | "es" | "ru" | "pt" => Ok(target),
        _ => anyhow::bail!("不支持的字幕翻译目标语言"),
    }
}

fn translation_key(source: &str, target: &str, text: &str) -> String {
    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    target.hash(&mut hasher);
    text.hash(&mut hasher);
    format!("asmr-translation-v1:{:016x}", hasher.finish())
}

fn translate_one(http: &Client, source: &str, target: &str, text: &str) -> Result<String> {
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    match google_translate(http, source, target, text) {
        Ok(translated) if !translated.trim().is_empty() => Ok(translated),
        _ => match mymemory_translate(http, source, target, text) {
            Ok(translated) if !translated.trim().is_empty() => Ok(translated),
            _ => anyhow::bail!("在线翻译服务暂时不可用，已保留原始字幕"),
        },
    }
}

fn google_translate(http: &Client, source: &str, target: &str, text: &str) -> Result<String> {
    let url = reqwest::Url::parse_with_params(
        GOOGLE_URL,
        &[
            ("client", "gtx"),
            ("sl", source),
            ("tl", target),
            ("dt", "t"),
            ("q", text),
        ],
    )
    .map_err(|_| anyhow::anyhow!("无法构造 Google 翻译请求"))?;
    let response = http
        .get(url)
        .send()
        .context("连接 Google 翻译失败")?
        .error_for_status()
        .context("Google 翻译请求失败")?;
    let value: serde_json::Value = response.json().context("Google 翻译响应格式错误")?;
    google_text(&value).context("Google 翻译未返回有效文本")
}

fn google_text(value: &serde_json::Value) -> Result<String> {
    let segments = value
        .as_array()
        .and_then(|array| array.first())
        .and_then(serde_json::Value::as_array)
        .context("Google 翻译结果结构无效")?;
    let mut output = String::new();
    for segment in segments {
        if let Some(part) = segment.as_array().and_then(|array| array.first()) {
            if let Some(text) = part.as_str() {
                output.push_str(text);
            }
        }
    }
    if output.is_empty() {
        anyhow::bail!("Google 翻译结果为空");
    }
    Ok(output)
}

fn mymemory_translate(http: &Client, source: &str, target: &str, text: &str) -> Result<String> {
    let langpair = format!("{source}|{target}");
    let url = reqwest::Url::parse_with_params(
        MYMEMORY_URL,
        &[("q", text), ("langpair", langpair.as_str())],
    )
    .map_err(|_| anyhow::anyhow!("无法构造备用翻译请求"))?;
    let response = http
        .get(url)
        .send()
        .context("连接备用翻译服务失败")?
        .error_for_status()
        .context("备用翻译服务请求失败")?;
    let value: serde_json::Value = response.json().context("备用翻译响应格式错误")?;
    let translated = value
        .pointer("/responseData/translatedText")
        .and_then(serde_json::Value::as_str)
        .context("备用翻译服务未返回有效文本")?;
    Ok(decode_entities(translated))
}

fn decode_entities(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

pub fn detect_language<'a>(texts: impl IntoIterator<Item = &'a str>) -> &'static str {
    let mut scores = [0u32; 6];
    for text in texts {
        for character in text.chars() {
            let code = character as u32;
            let index = match code {
                0x3040..=0x30FF | 0x31F0..=0x31FF => 0,
                0xAC00..=0xD7AF | 0x1100..=0x11FF => 1,
                0x0400..=0x052F => 2,
                0x0600..=0x06FF => 3,
                0x0E00..=0x0E7F => 4,
                0x4E00..=0x9FFF | 0x3400..=0x4DBF => 5,
                _ => continue,
            };
            scores[index] += 1;
        }
    }
    if scores.iter().all(|score| *score == 0) {
        return "en";
    }
    let index = scores
        .iter()
        .enumerate()
        .max_by_key(|(_, score)| **score)
        .map(|(index, _)| index)
        .unwrap_or(0);
    match index {
        0 => "ja",
        1 => "ko",
        2 => "ru",
        3 => "ar",
        4 => "th",
        5 => "zh-CN",
        _ => "en",
    }
}

fn is_han_only(text: &str) -> bool {
    let mut has_han = false;
    for character in text.chars() {
        let code = character as u32;
        if matches!(code, 0x4E00..=0x9FFF | 0x3400..=0x4DBF) {
            has_han = true;
        } else if !character.is_whitespace()
            && !matches!(
                character,
                '。' | '、'
                    | '，'
                    | '.'
                    | '!'
                    | '?'
                    | '！'
                    | '？'
                    | '…'
                    | '-'
                    | '「'
                    | '」'
                    | '『'
                    | '』'
            )
        {
            return false;
        }
    }
    has_han
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_scripts_without_ambiguous_auto_mode() {
        assert_eq!(detect_language(["こんにちは"]), "ja");
        assert_eq!(detect_language(["안녕하세요"]), "ko");
        assert_eq!(detect_language(["Hello world"]), "en");
        assert_eq!(detect_language(["你好，世界"]), "zh-CN");
        assert_eq!(detect_language(["Привет"]), "ru");
    }

    #[test]
    fn chinese_text_is_not_sent_for_chinese_translation() {
        assert!(is_han_only("你好，世界。"));
        assert!(!is_han_only("これは日本語です"));
        assert!(!is_han_only("Hello 世界"));
        assert!(!is_han_only("。"));
    }

    #[test]
    fn parses_nested_google_response() {
        let value = serde_json::json!([[["你好", "Hello", null, null, 10]], null, "ja"]);
        assert_eq!(google_text(&value).unwrap(), "你好");
        assert!(google_text(&serde_json::json!({})).is_err());
    }

    #[test]
    fn target_language_is_allowlisted() {
        assert_eq!(normalize_target("zh-CN").unwrap(), "zh-CN");
        assert!(normalize_target("../../").is_err());
    }

    #[test]
    fn translation_keys_do_not_contain_subtitle_text() {
        let key = translation_key("ja", "zh-CN", "秘密の字幕");
        assert!(!key.contains('秘'));
        assert_eq!(key, translation_key("ja", "zh-CN", "秘密の字幕"));
        assert_ne!(key, translation_key("ja", "zh-CN", "別の字幕"));
    }
}
