use anyhow::Result;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperCard {
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<u32>,
    pub doi: Option<String>,
    pub source: String,
    pub extracted_text: String,
    pub summary: Option<String>,
    pub bibtex: String,
}

#[derive(Deserialize)]
struct PyPdfOutput {
    ok: bool,
    filename: Option<String>,
    page_count: Option<usize>,
    extracted_text: Option<String>,
    error_code: Option<String>,
    error: Option<String>,
}

fn python_candidates() -> Vec<String> {
    let mut candidates = Vec::new();
    let mut push_unique = |val: String| {
        let trimmed = val.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        #[cfg(windows)]
        if trimmed.to_ascii_lowercase().contains("\\windowsapps\\python") {
            return;
        }
        if !candidates.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&trimmed)) {
            candidates.push(trimmed);
        }
    };

    if let Ok(custom) = std::env::var("WELKIN_PYTHON") {
        push_unique(custom);
    }
    push_unique("python".to_string());
    if let Ok(conda_py) = std::env::var("CONDA_PYTHON_EXE") {
        push_unique(conda_py);
    }

    #[cfg(windows)]
    if let Ok(out) = Command::new("where.exe").arg("python").output() {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                push_unique(line.to_string());
            }
        }
    }

    #[cfg(not(windows))]
    {
        push_unique("python3".to_string());
    }

    candidates
}

pub struct WelkinCatch {
    http: Client,
}

impl Default for WelkinCatch {
    fn default() -> Self {
        Self::new()
    }
}

impl WelkinCatch {
    pub fn new() -> Self {
        let http = Client::builder()
            .user_agent("WelkinCatch/0.1 (mailto:research@welkin-mind.local)")
            .timeout(std::time::Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { http }
    }

    /// 综合捕获入口：优先解析本地 papers/ 目录下的相关 PDF，不相关则跳过并转向在线检索
    pub async fn catch_papers(&self, query: &str, limit: usize) -> Result<Vec<PaperCard>> {
        let local_cards = self.scan_and_parse_local_pdfs("papers");
        let mut cards = Vec::new();
        for card in local_cards {
            if is_local_card_relevant(&card, query) {
                cards.push(card);
            } else {
                println!(
                    "    [WelkinCatch PDF] 本地文献 ({}) 与当前检索词 \"{}\" 主题不匹配，已跳过。",
                    card.title, query
                );
            }
        }

        if cards.is_empty() {
            if let Ok(mut online) = self.try_crossref(query, limit).await {
                cards.append(&mut online);
            }
        }

        if cards.is_empty() {
            println!("    [WelkinCatch 提示] papers/ 目录为空且在线库不可达，使用离线占位卡片。");
            cards.push(PaperCard {
                title: format!("Offline Placeholder for: {}", query),
                authors: vec!["Local Corpus".to_string()],
                year: Some(2026),
                doi: None,
                source: "offline_fallback".to_string(),
                extracted_text: String::new(),
                summary: Some("请将相关 PDF 论文放入 papers/ 目录以进行深度提取".to_string()),
                bibtex: format!("@misc{{welkin_offline_1,\n  title = {{{}}},\n  year = {{2026}}\n}}", query),
            });
        }

        Ok(cards)
    }

    /// 扫描 papers/ 目录并调用 Python worker 提取真实 PDF 文本
    fn scan_and_parse_local_pdfs(&self, dir: &str) -> Vec<PaperCard> {
        let mut local_cards = Vec::new();
        let Ok(entries) = fs::read_dir(Path::new(dir)) else { return local_cards; };

        for (idx, entry) in entries.flatten().enumerate() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("pdf")) == Some(true) {
                let path_str = path.to_string_lossy().to_string();
                println!("    [WelkinCatch PDF] 正在调用 Python 解析本地文献: {}", path_str);

                let candidates = python_candidates();
                let mut last_notice: Option<String> = None;

                let script_path = if Path::new("python-workers/parse_pdf.py").exists() {
                    "python-workers/parse_pdf.py"
                } else {
                    concat!(env!("CARGO_MANIFEST_DIR"), "/../../python-workers/parse_pdf.py")
                };

                for py_bin in &candidates {
                    let output = Command::new(py_bin)
                        .arg(script_path)
                        .arg(&path_str)
                        .env("PYTHONUTF8", "1")
                        .env("PYTHONIOENCODING", "utf-8")
                        .output();

                    match output {
                        Ok(out) if out.status.success() => {
                            let stdout = String::from_utf8_lossy(&out.stdout);
                            match serde_json::from_str::<PyPdfOutput>(&stdout) {
                                Ok(parsed) if parsed.ok => {
                                    let title = parsed.filename.unwrap_or_else(|| "Local_PDF".to_string());
                                    let text = parsed.extracted_text.unwrap_or_default();
                                    println!("      -> 成功提取 {} 页，共 {} 字符 (解释器: {})", parsed.page_count.unwrap_or(0), text.len(), py_bin);
                                    local_cards.push(PaperCard {
                                        title: title.clone(),
                                        authors: vec!["Local PDF Author".to_string()],
                                        year: Some(2026),
                                        doi: None,
                                        source: format!("local_pdf:{}", path_str),
                                        extracted_text: text,
                                        summary: None,
                                        bibtex: format!("@misc{{welkin_pdf_{},\n  title = {{{}}},\n  howpublished = {{Local PDF}}\n}}", idx + 1, title),
                                    });
                                    last_notice = None;
                                    break;
                                }
                                Ok(parsed) => {
                                    let msg = parsed.error.unwrap_or_default();
                                    let retryable = parsed.error_code.as_deref() == Some("missing_dependency");
                                    last_notice = Some(format!("      -> PDF 解析提示: {}", msg));
                                    if !retryable {
                                        break;
                                    }
                                }
                                Err(e) => {
                                    last_notice = Some(format!("      -> PDF 解析输出 JSON 异常 ({py_bin}): {e}"));
                                }
                            }
                        }
                        Ok(out) => {
                            last_notice = Some(format!(
                                "      -> Python 脚本执行失败 ({py_bin}): {}",
                                String::from_utf8_lossy(&out.stderr).trim()
                            ));
                        }
                        Err(e) => {
                            last_notice = Some(format!("      -> 无法启动 python 进程 ({py_bin}): {e}"));
                        }
                    }
                }

                if let Some(notice) = last_notice {
                    println!("{}", notice);
                }
            }
        }
        local_cards
    }

    async fn try_crossref(&self, query: &str, limit: usize) -> Result<Vec<PaperCard>> {
        let limit_str = limit.to_string();
        let response = self
            .http
            .get("https://api.crossref.org/works")
            .header("Accept", "application/json")
            .query(&[("query", query), ("rows", limit_str.as_str())])
            .send()
            .await?;

        let status = response.status();
        let raw_text = response.text().await?;
        if !status.is_success() || raw_text.trim().is_empty() {
            anyhow::bail!("HTTP {}", status);
        }

        let resp: serde_json::Value = serde_json::from_str(&raw_text)?;
        Ok(parse_crossref_response(&resp))
    }
}

fn extract_query_tokens(query: &str) -> Vec<String> {
    const STOPWORDS: &[&str] = &[
        "the", "and", "for", "with", "from", "into", "that", "this", "based", "using",
        "study", "research", "paper", "papers", "survey", "review", "overview",
        "introduction", "analysis", "comparison", "between", "via", "vs",
    ];
    query
        .split(|c: char| !c.is_alphanumeric() && c != '.' && c != '-')
        .map(|s| s.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase())
        .filter(|s| s.len() >= 2 && !STOPWORDS.contains(&s.as_str()))
        .collect()
}

pub fn is_local_card_relevant(card: &PaperCard, query: &str) -> bool {
    let tokens = extract_query_tokens(query);
    if tokens.is_empty() {
        return true;
    }
    let haystack = format!("{} {}", card.title, card.extracted_text).to_ascii_lowercase();
    let matched = tokens.iter().filter(|tok| haystack.contains(tok.as_str())).count();
    let required = (tokens.len() * 2).div_ceil(3);
    matched >= required
}

fn strip_markup_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_crossref_response(resp: &serde_json::Value) -> Vec<PaperCard> {
    let mut cards = Vec::new();
    if let Some(items) = resp["message"]["items"].as_array() {
        for (idx, item) in items.iter().enumerate() {
            let title = item["title"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_str())
                .unwrap_or("Untitled")
                .to_string();
            let doi = item["DOI"].as_str().map(String::from);
            let year = item["published"]["date-parts"]
                .as_array()
                .and_then(|o| o.first())
                .and_then(|i| i.as_array())
                .and_then(|p| p.first())
                .and_then(|y| y.as_u64())
                .map(|y| y as u32);
            let authors: Vec<String> = item["author"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|a| {
                            let full = format!(
                                "{} {}",
                                a["given"].as_str().unwrap_or(""),
                                a["family"].as_str().unwrap_or("")
                            )
                            .trim()
                            .to_string();
                            if full.is_empty() { None } else { Some(full) }
                        })
                        .take(5)
                        .collect()
                })
                .unwrap_or_default();

            let cite_key = format!("welkin_{}_{}", year.unwrap_or(2026), idx + 1);
            let author_str = if authors.is_empty() {
                "Unknown".to_string()
            } else {
                authors.join(" and ")
            };
            let bibtex = format!(
                "@article{{{},\n  title = {{{}}},\n  author = {{{}}},\n  year = {{{}}},\n  doi = {{{}}}\n}}",
                cite_key,
                title,
                author_str,
                year.unwrap_or(2026),
                doi.as_deref().unwrap_or("N/A")
            );

            let summary = item["abstract"]
                .as_str()
                .map(strip_markup_tags)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(600).collect());

            cards.push(PaperCard {
                title,
                authors,
                year,
                doi,
                source: "crossref".to_string(),
                extracted_text: String::new(),
                summary,
                bibtex,
            });
        }
    }
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_crossref_response() {
        let payload = serde_json::json!({
            "message": {
                "items": [{
                    "title": ["Small Models for Science"],
                    "DOI": "10.1000/test",
                    "published": { "date-parts": [[2025, 6, 1]] },
                    "author": [{ "given": "Alice", "family": "Zhang" }]
                }]
            }
        });
        let cards = parse_crossref_response(&payload);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].title, "Small Models for Science");
        assert_eq!(cards[0].year, Some(2025));
        assert_eq!(cards[0].authors, vec!["Alice Zhang"]);
        assert!(cards[0].bibtex.contains("welkin_2025_1"));
    }

    #[test]
    fn test_scan_missing_dir_returns_empty() {
        let catcher = WelkinCatch::new();
        let cards = catcher.scan_and_parse_local_pdfs("__nonexistent_dir__");
        assert!(cards.is_empty());
    }

    #[test]
    fn test_scan_local_papers_falls_back_to_working_python() {
        let catcher = WelkinCatch::new();
        let cards = catcher.scan_and_parse_local_pdfs("../../papers");
        assert!(!cards.is_empty(), "expected local PDF in papers/ to be parsed");
        assert!(cards[0].extracted_text.contains("3B Small Language Models"));
        assert!(is_local_card_relevant(&cards[0], "small language models extraction"));
        assert!(!is_local_card_relevant(&cards[0], "Transformer Architecture introduction"));
    }

    #[test]
    fn test_strip_markup_tags_cleans_crossref_abstract() {
        let raw = "<jats:p>Attention <jats:italic>is</jats:italic> all you need.</jats:p>";
        assert_eq!(strip_markup_tags(raw), "Attention is all you need.");
    }
}
