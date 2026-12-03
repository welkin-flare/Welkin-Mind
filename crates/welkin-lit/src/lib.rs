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
    error: Option<String>,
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

    /// 综合捕获入口：优先解析本地 papers/ 目录下的真实 PDF，若为空再尝试在线检索
    pub async fn catch_papers(&self, query: &str, limit: usize) -> Result<Vec<PaperCard>> {
        let mut cards = self.scan_and_parse_local_pdfs("papers");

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

                let output = Command::new("python")
                    .arg("python-workers/parse_pdf.py")
                    .arg(&path_str)
                    .output();

                match output {
                    Ok(out) if out.status.success() => {
                        let stdout = String::from_utf8_lossy(&out.stdout);
                        if let Ok(parsed) = serde_json::from_str::<PyPdfOutput>(&stdout) {
                            if parsed.ok {
                                let title = parsed.filename.unwrap_or_else(|| "Local_PDF".to_string());
                                let text = parsed.extracted_text.unwrap_or_default();
                                println!("      -> 成功提取 {} 页，共 {} 字符", parsed.page_count.unwrap_or(0), text.len());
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
                            } else {
                                println!("      -> PDF 解析提示: {}", parsed.error.unwrap_or_default());
                            }
                        }
                    }
                    Ok(out) => {
                        println!("      -> Python 脚本执行失败: {}", String::from_utf8_lossy(&out.stderr));
                    }
                    Err(e) => {
                        println!("      -> 无法启动 python 进程: {e}");
                    }
                }
            }
        }
        local_cards
    }

    async fn try_crossref(&self, query: &str, limit: usize) -> Result<Vec<PaperCard>> {
        let limit_str = limit.to_string();
        let response = self
            .http
            .get("https://crossref.org")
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
        let mut cards = Vec::new();
        if let Some(items) = resp["message"]["items"].as_array() {
            for (idx, item) in items.iter().enumerate() {
                let title = item["title"].as_array().and_then(|a| a.first()).and_then(|v| v.as_str()).unwrap_or("Untitled").to_string();
                let doi = item["DOI"].as_str().map(String::from);
                let year = item["published"]["date-parts"].as_array()
                    .and_then(|o| o.first()).and_then(|i| i.as_array()).and_then(|p| p.first()).and_then(|y| y.as_u64()).map(|y| y as u32);
                let authors: Vec<String> = item["author"].as_array().map(|arr| {
                    arr.iter().filter_map(|a| {
                        let full = format!("{} {}", a["given"].as_str().unwrap_or(""), a["family"].as_str().unwrap_or("")).trim().to_string();
                        if full.is_empty() { None } else { Some(full) }
                    }).take(5).collect()
                }).unwrap_or_default();

                let cite_key = format!("welkin_{}_{}", year.unwrap_or(2026), idx + 1);
                let author_str = if authors.is_empty() { "Unknown".to_string() } else { authors.join(" and ") };
                let bibtex = format!(
                    "@article{{{},\n  title = {{{}}},\n  author = {{{}}},\n  year = {{{}}},\n  doi = {{{}}}\n}}",
                    cite_key, title, author_str, year.unwrap_or(2026), doi.as_deref().unwrap_or("N/A")
                );

                cards.push(PaperCard { title, authors, year, doi, source: "crossref".to_string(), extracted_text: String::new(), summary: None, bibtex });
            }
        }
        Ok(cards)
    }
}
