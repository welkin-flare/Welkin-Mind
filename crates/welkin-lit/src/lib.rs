use anyhow::{bail, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperCard {
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<u32>,
    pub doi: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub pdf_url: Option<String>,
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
    if let Ok(out) = std::process::Command::new("where.exe").arg("python").output()
        && out.status.success()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            push_unique(line.to_string());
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

pub fn list_local_pdfs(dir: &str) -> Vec<String> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(Path::new(dir)) else { return files; };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("pdf")) == Some(true) {
            files.push(path.to_string_lossy().replace('\\', "/"));
        }
    }
    files.sort();
    files
}

impl WelkinCatch {
    pub fn new() -> Self {
        let http = Client::builder()
            .user_agent("WelkinCatch/0.1 (mailto:research@welkin-mind.local)")
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { http }
    }

    /// 综合捕获入口：优先解析本地 papers/ 目录下的相关 PDF，同时调用 arXiv Atom 1.0 API（失败时回退 Crossref）
    pub async fn catch_papers(&self, query: &str, limit: usize) -> Result<Vec<PaperCard>> {
        let local_cards = self.scan_and_parse_local_pdfs("papers").await;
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

        if cards.len() < limit {
            let need = limit - cards.len();
            match self.try_arxiv(query, need).await {
                Ok(mut arxiv_cards) if !arxiv_cards.is_empty() => {
                    cards.append(&mut arxiv_cards);
                }
                Ok(_) => {
                    println!("    [WelkinCatch arXiv] 未检索到匹配论文，尝试 Crossref 备用接口...");
                    if let Ok(mut online) = self.try_crossref(query, need).await {
                        cards.append(&mut online);
                    }
                }
                Err(e) => {
                    println!("    [WelkinCatch arXiv] 请求失败 ({e})，尝试 Crossref 备用接口...");
                    if let Ok(mut online) = self.try_crossref(query, need).await {
                        cards.append(&mut online);
                    }
                }
            }
        }

        if cards.is_empty() {
            println!("    [WelkinCatch 提示] papers/ 目录无匹配文献且 arXiv/Crossref 不可达，使用离线占位卡片。");
            cards.push(PaperCard {
                title: format!("Offline Placeholder for: {}", query),
                authors: vec!["Local Corpus".to_string()],
                year: Some(2026),
                doi: None,
                url: None,
                pdf_url: None,
                source: "offline_fallback".to_string(),
                extracted_text: String::new(),
                summary: Some("请检查网络连接（arXiv API）或将相关 PDF 论文放入 papers/ 目录".to_string()),
                bibtex: format!("@misc{{welkin_offline_1,\n  title = {{{}}},\n  year = {{2026}}\n}}", query),
            });
        }

        Ok(cards)
    }

    /// 扫描 papers/ 目录并调用 Python worker 提取真实 PDF 文本
    async fn scan_and_parse_local_pdfs(&self, dir: &str) -> Vec<PaperCard> {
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
                    let mut cmd = Command::new(py_bin);
                    cmd.arg(script_path)
                        .arg(&path_str)
                        .env("PYTHONUTF8", "1")
                        .env("PYTHONIOENCODING", "utf-8")
                        .kill_on_drop(true);
                    let output = match tokio::time::timeout(Duration::from_secs(30), cmd.output()).await {
                        Ok(res) => res,
                        Err(_) => {
                            last_notice = Some(format!("      -> PDF 解析超时 ({py_bin})"));
                            continue;
                        }
                    };

                    match output {
                        Ok(out) if out.status.success() => {
                            let stdout = String::from_utf8_lossy(&out.stdout);
                            match serde_json::from_str::<PyPdfOutput>(&stdout) {
                                Ok(parsed) if parsed.ok => {
                                    let title = parsed.filename.unwrap_or_else(|| "Local_PDF".to_string());
                                    let text = parsed.extracted_text.unwrap_or_default();
                                    let file_url = path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .map(|name| format!("/papers/{}", urlencoding::encode(name)));
                                    println!("      -> 成功提取 {} 页，共 {} 字符 (解释器: {})", parsed.page_count.unwrap_or(0), text.len(), py_bin);
                                    local_cards.push(PaperCard {
                                        title: title.clone(),
                                        authors: vec!["Local PDF Author".to_string()],
                                        year: Some(2026),
                                        doi: None,
                                        url: file_url.clone(),
                                        pdf_url: file_url,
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

    /// 调用官方 arXiv API (`export.arxiv.org/api/query`) 获取 Atom 1.0 文献列表
    pub async fn try_arxiv(&self, query: &str, limit: usize) -> Result<Vec<PaperCard>> {
        let search_expr = build_arxiv_search_query(query);
        let cards = self.query_arxiv_endpoint(&search_expr, limit).await?;
        if !cards.is_empty() {
            return Ok(cards);
        }

        // 若多词 AND 检索过严导致 0 命中，则放宽为前 2 个核心词重试一次
        let relaxed_terms: Vec<&str> = query
            .split_whitespace()
            .filter(|w| w.is_ascii() && w.len() >= 2)
            .take(2)
            .collect();
        if relaxed_terms.len() == 2 {
            let relaxed_expr = format!("all:{} AND all:{}", relaxed_terms[0], relaxed_terms[1]);
            if relaxed_expr != search_expr {
                return self.query_arxiv_endpoint(&relaxed_expr, limit).await;
            }
        }
        Ok(cards)
    }

    async fn query_arxiv_endpoint(&self, search_expr: &str, limit: usize) -> Result<Vec<PaperCard>> {
        let limit_str = limit.max(1).to_string();
        let params = [
            ("search_query", search_expr),
            ("start", "0"),
            ("max_results", limit_str.as_str()),
            ("sortBy", "relevance"),
        ];

        let mut last_err = None;
        for endpoint in [
            "https://export.arxiv.org/api/query",
            "http://export.arxiv.org/api/query",
        ] {
            match self.http.get(endpoint).query(&params).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let xml_text = resp.text().await?;
                    if !status.is_success() {
                        last_err = Some(anyhow::anyhow!("arXiv API 返回 HTTP {}", status));
                        continue;
                    }
                    return parse_arxiv_atom(&xml_text);
                }
                Err(err) => {
                    last_err = Some(err.into());
                }
            }
        }

        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("无法访问 arXiv API")))
    }

    /// 下载论文 PDF 到指定路径并校验 `%PDF-` 文件头（供只读离线沙盒摘取真实图像使用）
    pub async fn download_pdf_to(&self, url: &str, dest: &Path) -> Result<usize> {
        let response = self
            .http
            .get(url)
            .timeout(Duration::from_secs(45))
            .send()
            .await?;

        let status = response.status();
        if !status.is_success() {
            bail!("下载论文 PDF 失败 ({url}): HTTP {status}");
        }
        let bytes = response.bytes().await?;
        if !is_valid_pdf_bytes(&bytes) {
            bail!("下载内容非有效 PDF 文件 ({url})");
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(dest, &bytes)?;
        Ok(bytes.len())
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

pub fn build_arxiv_search_query(query: &str) -> String {
    let trimmed = query.trim();
    if ["all:", "ti:", "au:", "abs:", "cat:"]
        .iter()
        .any(|prefix| trimmed.contains(prefix))
    {
        return trimmed.to_string();
    }
    let parts: Vec<String> = trimmed
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '.')
                .to_string()
        })
        .filter(|w| !w.is_empty())
        .take(5)
        .map(|w| format!("all:{w}"))
        .collect();
    if parts.is_empty() {
        "all:electron".to_string()
    } else {
        parts.join(" AND ")
    }
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 解析 arXiv 官方 Atom 1.0 XML 响应（`export.arxiv.org/api/query`）
pub fn parse_arxiv_atom(xml: &str) -> Result<Vec<PaperCard>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut cards = Vec::new();
    let mut in_entry = false;
    let mut in_author = false;
    let mut current_tag = String::new();

    let mut title = String::new();
    let mut summary = String::new();
    let mut id_url = String::new();
    let mut published = String::new();
    let mut current_author = String::new();
    let mut authors: Vec<String> = Vec::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = name.rsplit(':').next().unwrap_or(&name).to_string();
                if local == "entry" {
                    in_entry = true;
                    title.clear();
                    summary.clear();
                    id_url.clear();
                    published.clear();
                    authors.clear();
                    current_author.clear();
                } else if in_entry && local == "author" {
                    in_author = true;
                    current_author.clear();
                } else if in_entry {
                    current_tag = local;
                }
            }
            Ok(Event::Text(e)) if in_entry => {
                let text = e.unescape().unwrap_or_default();
                if in_author && current_tag == "name" {
                    current_author.push_str(&text);
                } else {
                    match current_tag.as_str() {
                        "title" => title.push_str(&text),
                        "summary" => summary.push_str(&text),
                        "id" => id_url.push_str(&text),
                        "published" => published.push_str(&text),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = name.rsplit(':').next().unwrap_or(&name);
                if local == "name" && in_author {
                    let clean_author = normalize_ws(&current_author);
                    if !clean_author.is_empty() && authors.len() < 5 {
                        authors.push(clean_author);
                    }
                    current_author.clear();
                } else if local == "author" {
                    in_author = false;
                } else if local == "entry" && in_entry {
                    in_entry = false;
                    let clean_title = normalize_ws(&title);
                    let clean_summary = normalize_ws(&summary);
                    let clean_id = id_url.trim().to_string();
                    let clean_pub = published.trim().to_string();

                    let year = clean_pub.get(0..4).and_then(|y| y.parse::<u32>().ok());
                    let arxiv_id = clean_id.split("/abs/").nth(1).map(|s| s.to_string());
                    let paper_url = if let Some(id) = &arxiv_id {
                        Some(format!("https://arxiv.org/abs/{id}"))
                    } else if clean_id.starts_with("http://") || clean_id.starts_with("https://") {
                        Some(clean_id.replacen("http://", "https://", 1))
                    } else {
                        None
                    };
                    let pdf_url = arxiv_id
                        .as_ref()
                        .map(|id| format!("https://arxiv.org/pdf/{id}"));
                    let cite_key = format!("welkin_arxiv_{}_{}", year.unwrap_or(2026), cards.len() + 1);
                    let author_str = if authors.is_empty() {
                        "Unknown".to_string()
                    } else {
                        authors.join(" and ")
                    };
                    let bibtex = format!(
                        "@article{{{},\n  title = {{{}}},\n  author = {{{}}},\n  year = {{{}}},\n  eprint = {{{}}},\n  archivePrefix = {{arXiv}},\n  url = {{{}}}\n}}",
                        cite_key,
                        clean_title,
                        author_str,
                        year.unwrap_or(2026),
                        arxiv_id.as_deref().unwrap_or("N/A"),
                        paper_url.as_deref().unwrap_or(clean_id.as_str())
                    );

                    let summary_opt = if clean_summary.is_empty() {
                        None
                    } else {
                        Some(clean_summary.chars().take(800).collect())
                    };

                    cards.push(PaperCard {
                        title: if clean_title.is_empty() { "Untitled".to_string() } else { clean_title },
                        authors: authors.clone(),
                        year,
                        doi: arxiv_id.map(|id| format!("arXiv:{id}")),
                        url: paper_url,
                        pdf_url,
                        source: "arxiv".to_string(),
                        extracted_text: String::new(),
                        summary: summary_opt,
                        bibtex,
                    });
                }
                current_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => bail!("解析 arXiv Atom XML 出错: {e}"),
            _ => {}
        }
        buf.clear();
    }
    Ok(cards)
}

pub fn is_valid_pdf_bytes(bytes: &[u8]) -> bool {
    bytes.len() > 8 && bytes.starts_with(b"%PDF-")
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
        return false;
    }
    let haystack = format!("{} {}", card.title, card.extracted_text).to_ascii_lowercase();
    let matched = tokens.iter().filter(|tok| haystack.contains(tok.as_str())).count();
    let required = (tokens.len() * 3).div_ceil(4);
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

            let url = item["URL"]
                .as_str()
                .map(String::from)
                .or_else(|| doi.as_ref().map(|d| format!("https://doi.org/{d}")));
            let pdf_url = item["link"]
                .as_array()
                .and_then(|links| {
                    links.iter().find_map(|l| {
                        let is_pdf = l["content-type"]
                            .as_str()
                            .map(|ct| ct.eq_ignore_ascii_case("application/pdf"))
                            .unwrap_or(false);
                        if is_pdf {
                            l["URL"].as_str().map(String::from)
                        } else {
                            None
                        }
                    })
                });

            let cite_key = format!("welkin_{}_{}", year.unwrap_or(2026), idx + 1);
            let author_str = if authors.is_empty() {
                "Unknown".to_string()
            } else {
                authors.join(" and ")
            };
            let bibtex = format!(
                "@article{{{},\n  title = {{{}}},\n  author = {{{}}},\n  year = {{{}}},\n  doi = {{{}}},\n  url = {{{}}}\n}}",
                cite_key,
                title,
                author_str,
                year.unwrap_or(2026),
                doi.as_deref().unwrap_or("N/A"),
                url.as_deref().unwrap_or("N/A")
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
                url,
                pdf_url,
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
        assert_eq!(cards[0].url.as_deref(), Some("https://doi.org/10.1000/test"));
        assert!(cards[0].bibtex.contains("welkin_2025_1"));
    }

    #[tokio::test]
    async fn test_scan_missing_dir_returns_empty() {
        let catcher = WelkinCatch::new();
        let cards = catcher.scan_and_parse_local_pdfs("__nonexistent_dir__").await;
        assert!(cards.is_empty());
    }

    #[tokio::test]
    async fn test_scan_local_papers_falls_back_to_working_python() {
        let catcher = WelkinCatch::new();
        let cards = catcher.scan_and_parse_local_pdfs("../../papers").await;
        assert!(!cards.is_empty(), "expected local PDF in papers/ to be parsed");
        assert!(cards[0].extracted_text.contains("3B Small Language Models"));
        assert!(is_local_card_relevant(&cards[0], "small language models extraction"));
        assert!(!is_local_card_relevant(&cards[0], "large language models finance"));
        assert!(!is_local_card_relevant(&cards[0], "Transformer Architecture introduction"));
        assert!(!is_local_card_relevant(&cards[0], ""));
    }

    #[test]
    fn test_strip_markup_tags_cleans_crossref_abstract() {
        let raw = "<jats:p>Attention <jats:italic>is</jats:italic> all you need.</jats:p>";
        assert_eq!(strip_markup_tags(raw), "Attention is all you need.");
    }

    #[test]
    fn test_build_arxiv_search_query() {
        assert_eq!(build_arxiv_search_query("electron"), "all:electron");
        assert_eq!(
            build_arxiv_search_query("small language models"),
            "all:small AND all:language AND all:models"
        );
        assert_eq!(build_arxiv_search_query("all:electron"), "all:electron");
    }

    #[test]
    fn test_parse_arxiv_atom_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>ArXiv Query: search_query=all:electron&amp;id_list=&amp;start=0&amp;max_results=10</title>
  <entry>
    <id>http://arxiv.org/abs/2401.12345v1</id>
    <published>2024-01-22T18:00:00Z</published>
    <title>Electron Transport &amp;
      Quantum Effects</title>
    <summary>We study electron transport
      in nanoscale devices.</summary>
    <author><name>Alice Zhang</name></author>
    <author><name>Bob Chen</name></author>
  </entry>
</feed>"#;
        let cards = parse_arxiv_atom(xml).expect("atom xml should parse");
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].title, "Electron Transport & Quantum Effects");
        assert_eq!(cards[0].year, Some(2024));
        assert_eq!(cards[0].doi.as_deref(), Some("arXiv:2401.12345v1"));
        assert_eq!(cards[0].url.as_deref(), Some("https://arxiv.org/abs/2401.12345v1"));
        assert_eq!(cards[0].pdf_url.as_deref(), Some("https://arxiv.org/pdf/2401.12345v1"));
        assert_eq!(cards[0].source, "arxiv");
        assert_eq!(cards[0].authors, vec!["Alice Zhang", "Bob Chen"]);
        assert_eq!(
            cards[0].summary.as_deref(),
            Some("We study electron transport in nanoscale devices.")
        );
        assert!(cards[0].bibtex.contains("archivePrefix = {arXiv}"));
        assert!(cards[0].bibtex.contains("eprint = {2401.12345v1}"));
    }

    #[test]
    fn test_is_valid_pdf_bytes() {
        assert!(is_valid_pdf_bytes(b"%PDF-1.5\n..."));
        assert!(!is_valid_pdf_bytes(b"<html>not a pdf</html>"));
        assert!(!is_valid_pdf_bytes(b"%PDF"));
    }
}
