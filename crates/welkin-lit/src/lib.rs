use anyhow::{bail, Context, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperCard {
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<u32>,
    pub arxiv_id: Option<String>,
    pub abstract_text: String,
    pub bibtex: String,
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
            .user_agent("WelkinCatch/0.1 (Welkin-Mind Research Agent)")
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { http }
    }

    /// 调用免费免 Key 的 arXiv 官方 API 捕获真实学术论文
    pub async fn catch_arxiv(&self, query: &str, limit: usize) -> Result<Vec<PaperCard>> {
        let clean_query: String = query
            .split_whitespace()
            .take(5)
            .collect::<Vec<_>>()
            .join(" AND all:");
        let search_expr = format!("all:{}", clean_query);
        let limit_str = limit.to_string();

        let response = self
            .http
            .get("https://arxiv.org")
            .query(&[
                ("search_query", search_expr.as_str()),
                ("start", "0"),
                ("max_results", limit_str.as_str()),
                ("sortBy", "relevance"),
            ])
            .send()
            .await
            .context("WelkinCatch 连接 arXiv API 失败，请检查网络")?;

        let status = response.status();
        let xml_text = response.text().await.context("读取 arXiv XML 响应失败")?;
        if !status.is_success() {
            bail!("arXiv 返回异常 HTTP {}", status);
        }

        parse_arxiv_atom(&xml_text)
    }
}

/// 解析 arXiv 标准 Atom XML 响应，生成带真实 BibTeX 的 PaperCard
fn parse_arxiv_atom(xml: &str) -> Result<Vec<PaperCard>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut cards = Vec::new();
    let mut in_entry = false;
    let mut in_author = false;
    let mut current_tag = String::new();

    let mut title = String::new();
    let mut summary = String::new();
    let mut id_url = String::new();
    let mut published = String::new();
    let mut authors: Vec<String> = Vec::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "entry" {
                    in_entry = true;
                    title.clear();
                    summary.clear();
                    id_url.clear();
                    published.clear();
                    authors.clear();
                } else if in_entry && name == "author" {
                    in_author = true;
                } else if in_entry {
                    current_tag = name;
                }
            }
            Ok(Event::Text(e)) if in_entry => {
                let text = e.unescape().unwrap_or_default().replace('\n', " ");
                if in_author && current_tag == "name" {
                    authors.push(text.trim().to_string());
                } else {
                    match current_tag.as_str() {
                        "title" => title.push_str(text.trim()),
                        "summary" => summary.push_str(text.trim()),
                        "id" => id_url.push_str(text.trim()),
                        "published" => published.push_str(text.trim()),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "author" {
                    in_author = false;
                } else if name == "entry" && in_entry {
                    in_entry = false;
                    let year = published.get(0..4).and_then(|y| y.parse::<u32>().ok());
                    let arxiv_id = id_url.split("/abs/").nth(1).map(|s| s.to_string());
                    let cite_key = format!("welkin_arxiv_{}", cards.len() + 1);
                    let author_str = if authors.is_empty() { "Unknown".to_string() } else { authors.join(" and ") };
                    let bibtex = format!(
                        "@article{{{},\n  title = {{{}}},\n  author = {{{}}},\n  year = {{{}}},\n  eprint = {{{}}},\n  archivePrefix = {{arXiv}}\n}}",
                        cite_key,
                        title,
                        author_str,
                        year.unwrap_or(2026),
                        arxiv_id.as_deref().unwrap_or("N/A")
                    );

                    cards.push(PaperCard {
                        title: title.clone(),
                        authors: authors.clone(),
                        year,
                        arxiv_id,
                        abstract_text: summary.clone(),
                        bibtex,
                    });
                }
                current_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => bail!("解析 arXiv XML 出错: {}", e),
            _ => {}
        }
        buf.clear();
    }
    Ok(cards)
}
