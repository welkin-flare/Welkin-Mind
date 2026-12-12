pub mod math;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};
use anyhow::{Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use welkin_core::{ResearchState, SubTask, TaskStatus, WorkerType};
pub use welkin_lit::{list_local_pdfs, WelkinCatch};
pub use welkin_sandbox::{SandboxDiagnostics, SandboxResult, WelkinSandbox};

#[derive(Debug, Clone)]
pub enum StepOutcome {
    Continue,
    PausedForHuman { reason: String },
    Completed,
}

pub struct OllamaClient {
    http: Client,
    base_url: String,
    model: String,
}

impl OllamaClient {
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(180))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { http, base_url: base_url.into(), model: model.into() }
    }

    pub async fn chat_json(&self, system_prompt: &str, user_prompt: &str) -> Result<(String, u64)> {
        let url = format!("{}/api/chat", self.base_url.trim_end_matches('/'));
        let body = json!({
            "model": self.model,
            "stream": false,
            "format": "json",
            "options": { "temperature": 0.2, "num_ctx": 8192 },
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        });
        let resp: serde_json::Value = self.http.post(&url).json(&body).send().await
            .context("无法连接本地 Ollama 服务")?.json().await.context("解析 Ollama JSON 失败")?;
        let content = resp["message"]["content"].as_str().unwrap_or("{}").to_string();
        let tokens = resp["prompt_eval_count"].as_u64().unwrap_or(0) + resp["eval_count"].as_u64().unwrap_or(0);
        Ok((content, tokens))
    }
}

#[derive(Deserialize)]
struct RawPlanResponse { tasks: Vec<RawPlanItem> }
#[derive(Deserialize)]
struct RawPlanItem { id: String, description: String, worker: String }
#[derive(Deserialize)]
struct PdfDigestResp { real_title: String, authors: Vec<String>, year: Option<u32>, key_findings: String }
#[derive(Deserialize)]
struct LatexSectionsResp { abstract_cn: String, literature_review_cn: String, conclusion_cn: String }
#[derive(Deserialize, Serialize)]
struct VerifyVerdict { passed: bool, feedback: String }

pub struct Orchestrator {
    llm: OllamaClient,
    catcher: WelkinCatch,
    sandbox: WelkinSandbox,
}

impl Orchestrator {
    pub fn new(ollama_url: impl Into<String>, model_name: impl Into<String>) -> Self {
        Self {
            llm: OllamaClient::new(ollama_url, model_name),
            catcher: WelkinCatch::new(),
            sandbox: WelkinSandbox::default(),
        }
    }

    pub async fn sandbox_status(&self) -> SandboxDiagnostics {
        self.sandbox.probe_status().await
    }

    pub async fn ensure_sandbox_ready(&self) -> Result<SandboxDiagnostics> {
        self.sandbox.ensure_ready().await
    }

    pub async fn step(&self, state: &mut ResearchState) -> Result<StepOutcome> {
        if let Err(err) = self.sandbox.ensure_ready().await {
            let reason = err.to_string();
            state.append_trace("SANDBOX_PREFLIGHT_BLOCKED", json!({ "reason": reason }));
            return Ok(StepOutcome::PausedForHuman { reason });
        }
        if let Some(reason) = state.budget.check_exceeded() {
            state.append_trace("BUDGET_HALT", json!({ "reason": reason }));
            return Ok(StepOutcome::PausedForHuman { reason: reason.to_string() });
        }
        if state.plan.is_empty() {
            state.plan = self.run_planner(state).await?;
            state.append_trace("PLAN_CREATED", serde_json::to_value(&state.plan)?);
            state.budget.current_step += 1;
            return Ok(StepOutcome::PausedForHuman { reason: "研究大纲已拆解完成，请人工审核并批准后执行".to_string() });
        }
        let Some(idx) = state.plan.iter().position(|t| matches!(t.status, TaskStatus::Pending | TaskStatus::Approved)) else {
            if let Some(waiting) = state.plan.iter().find_map(|t| {
                if let TaskStatus::AwaitingApproval { reason } = &t.status { Some(reason.clone()) } else { None }
            }) {
                return Ok(StepOutcome::PausedForHuman { reason: waiting });
            }
            state.append_trace("ALL_TASKS_DONE", json!({ "total_steps": state.budget.current_step }));
            return Ok(StepOutcome::Completed);
        };
        if state.plan[idx].worker == WorkerType::DockerSandbox && state.plan[idx].status == TaskStatus::Pending {
            let reason = format!("准备启动隔离沙盒执行实验任务 [{}]: {}", state.plan[idx].id, state.plan[idx].description);
            state.plan[idx].status = TaskStatus::AwaitingApproval { reason: reason.clone() };
            state.append_trace("SANDBOX_GATE_PAUSED", json!({ "task_id": state.plan[idx].id, "reason": reason }));
            return Ok(StepOutcome::PausedForHuman { reason });
        }
        state.plan[idx].status = TaskStatus::Running;
        let task_snapshot = state.plan[idx].clone();
        let exec_output = self.dispatch_executor(&task_snapshot, state).await?;
        state.append_trace("TASK_EXECUTED", json!({ "task_id": state.plan[idx].id, "output": exec_output }));

        state.plan[idx].status = TaskStatus::Verifying;
        let verdict = self.run_verifier(&task_snapshot, &exec_output, state).await?;
        state.append_trace("TASK_VERIFIED", json!({ "task_id": state.plan[idx].id, "verdict": verdict }));

        if verdict.passed {
            state.plan[idx].output_summary = Some(exec_output);
            state.plan[idx].status = TaskStatus::Done;
        } else {
            state.plan[idx].retry_count += 1;
            if state.plan[idx].retry_count >= 3 {
                state.plan[idx].status = TaskStatus::Failed { error: format!("连续 3 次未通过核验: {}", verdict.feedback) };
            } else {
                state.plan[idx].description.push_str(&format!("\n[Verifier 修正意见]: {}", verdict.feedback));
                state.plan[idx].status = TaskStatus::Approved;
            }
        }
        state.budget.current_step += 1;
        Ok(StepOutcome::Continue)
    }
    pub fn approve_all_waiting(state: &mut ResearchState) {
        for task in &mut state.plan {
            if matches!(task.status, TaskStatus::AwaitingApproval { .. }) {
                task.status = TaskStatus::Approved;
            }
        }
        state.append_trace("HUMAN_APPROVED", json!({ "status": "approved" }));
    }

    pub async fn synthesize_latex_report(&self, state: &mut ResearchState) -> Result<String> {
        let mut lit_context = String::new();
        for (i, card) in state.paper_cards.iter().enumerate() {
            let fallback_key = format!("welkin_local_{}", i + 1);
            let key = card["bibtex"]
                .as_str()
                .and_then(extract_bibtex_key)
                .unwrap_or(&fallback_key);
            let title = card["title"].as_str().unwrap_or("Untitled");
            let summary = card["summary"].as_str().unwrap_or("暂无摘要");
            lit_context.push_str(&format!("- 引用键 [\\cite{{{}}}] 论文《{}》：核心结论：{}\n", key, title, summary));
        }

        let mut figure_captions = std::collections::HashMap::<String, String>::new();
        for artifact in &state.artifacts {
            if artifact.ends_with("metrics.json")
                && let Ok(raw) = fs::read_to_string(artifact)
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
                && let Some(figs) = v["figures"].as_array()
            {
                for fig in figs {
                    if let Some(fname) = fig["file"].as_str() {
                        let paper = fig["paper_title"].as_str().unwrap_or("文献原文");
                        let cap = fig["caption"].as_str().unwrap_or("");
                        let page = fig["page"].as_u64().unwrap_or(1);
                        let desc = if cap.is_empty() {
                            format!("摘自《{paper}》第 {page} 页")
                        } else {
                            format!("摘自《{paper}》第 {page} 页：{cap}")
                        };
                        figure_captions.insert(fname.to_string(), escape_tex(&desc));
                    }
                }
            }
        }

        let mut figure_tex = String::new();
        for png_path in state.artifacts.iter().filter(|p| p.ends_with(".png")).take(4) {
            let norm = png_path.replace('\\', "/");
            let rel_path = norm.trim_start_matches("output/");
            let fname = Path::new(&norm)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("figure.png");
            let caption = figure_captions
                .get(fname)
                .cloned()
                .unwrap_or_else(|| "Welkin-Mind 隔离沙盒从论文原文摘取的图像".to_string());
            if !figure_tex.is_empty() {
                figure_tex.push_str("\n\n");
            }
            figure_tex.push_str(&format!(
                "\\begin{{figure}}[htbp]\n\\centering\n\\includegraphics[width=0.78\\textwidth]{{{rel_path}}}\n\\caption{{{caption}}}\n\\end{{figure}}"
            ));
        }

        let sys = "你是学术论文撰写助手。请根据课题与文献证据生成中文科研报告的三个章节（禁止使用未转义的 % _ & #，百分比请写'百分之'；在 JSON 字符串中使用 \\\\cite{...} 引用文献，不要使用 \\textcite）。严格输出 JSON：{\"abstract_cn\": \"摘要\", \"literature_review_cn\": \"文献综述与对比（可引用 \\\\cite{welkin_local_1}）\", \"conclusion_cn\": \"结论与展望\"}";
        let user = format!("研究课题：{}\n可用文献：\n{}\n沙盒产物：{:?}", state.prompt, lit_context, state.artifacts);
        let (raw_json, tokens) = self.llm.chat_json(sys, &user).await?;
        state.budget.used_tokens += tokens;

        let sections: LatexSectionsResp = serde_json::from_str(&raw_json).unwrap_or(LatexSectionsResp {
            abstract_cn: format!("本文围绕“{}”展开自动化文献调研与沙盒实验验证。", state.prompt),
            literature_review_cn: lit_context.clone(),
            conclusion_cn: "基于本地小参数模型与隔离沙盒验证，可在消费级设备上实现可审计科研辅助。".to_string(),
        });

        let tex = format!(
            "\\documentclass[12pt,a4paper]{{ctexart}}\n\\usepackage{{geometry,graphicx,hyperref,booktabs}}\n\\geometry{{left=2.5cm,right=2.5cm,top=2.5cm,bottom=2.5cm}}\n\\title{{\\textbf{{{}}}}}\n\\author{{Welkin-Mind Automated Research Agent}}\n\\date{{\\today}}\n\\begin{{document}}\n\\maketitle\n\\begin{{abstract}}\n{}\n\\end{{abstract}}\n\\section{{研究背景与任务拆解}}\n本研究由 Welkin-Mind 编排引擎自动拆解并执行，全程共经过 {} 步受控状态跃迁，所有步骤均已写入前向 SHA-256 防篡改账本。\n\\section{{文献证据综述与沙盒实验验证}}\n{}\n\n{}\n\\section{{结论与展望}}\n{}\n\\bibliographystyle{{plain}}\n\\bibliography{{references}}\n\\end{{document}}\n",
            escape_tex(&state.prompt), sanitize_tex(&sections.abstract_cn), state.budget.current_step,
            sanitize_tex(&sections.literature_review_cn), figure_tex, sanitize_tex(&sections.conclusion_cn)
        );
        state.append_trace("LATEX_REPORT_GENERATED", json!({ "artifacts": state.artifacts }));
        Ok(tex)
    }

    async fn run_planner(&self, state: &mut ResearchState) -> Result<Vec<SubTask>> {
        let sys = "你是 Welkin-Mind 的科研任务规划器。请围绕研究课题拆解为 2 个互补子任务：第1个必须是 'literature_engine'（围绕研究课题检索学术文献并提取数据），第2个必须是 'docker_sandbox'（在隔离沙盒中从捕获的论文 PDF 中摘取原文图像并整理图像元数据）。严格输出 JSON：{\"tasks\": [{\"id\": \"step-1\", \"description\": \"...\", \"worker\": \"literature_engine\"}, {\"id\": \"step-2\", \"description\": \"...\", \"worker\": \"docker_sandbox\"}]}";
        let user = format!("研究课题：{}", state.prompt);
        let (raw_json, tokens) = self.llm.chat_json(sys, &user).await?;
        state.budget.used_tokens += tokens;
        let parsed: RawPlanResponse = serde_json::from_str(&raw_json).with_context(|| format!("Planner JSON 异常: {raw_json}"))?;
        Ok(parsed.tasks.into_iter().map(|item| SubTask {
            id: item.id,
            description: item.description,
            worker: if item.worker == "docker_sandbox" { WorkerType::DockerSandbox } else { WorkerType::LiteratureEngine },
            status: TaskStatus::Pending,
            retry_count: 0,
            output_summary: None,
        }).collect())
    }
    async fn dispatch_executor(&self, task: &SubTask, state: &mut ResearchState) -> Result<String> {
        match task.worker {
            WorkerType::LiteratureEngine => {
                if !state.paper_cards.is_empty() {
                    println!("  [WelkinCatch 缓存] 复用已提取的 {} 篇文献卡片...", state.paper_cards.len());
                    return Ok(serde_json::to_string_pretty(&state.paper_cards)?);
                }
                let kw_sys = "You are an academic search keyword translator. Translate the user's research topic into 2 to 3 concise English ASCII search terms separated by spaces for querying arXiv. Example: \"外汇的去中心化对全球市场的影响\" -> {\"query\": \"decentralized foreign exchange\"}. Never output Chinese, commas, or generic words like extraction/PDF unless the topic itself is about them. Strictly output JSON: {\"query\": \"english keywords\"}";
                let kw_input = format!("研究课题：{}", state.prompt);
                let (kw_json, tokens) = self.llm.chat_json(kw_sys, &kw_input).await?;
                state.budget.used_tokens += tokens;

                let mut query_text = parse_search_query_from_json(&kw_json);
                if query_text.is_empty() {
                    let retry_sys = "Translate this topic into 2 English words only. Output JSON: {\"query\": \"word1 word2\"}";
                    if let Ok((retry_json, r_tokens)) = self.llm.chat_json(retry_sys, &state.prompt).await {
                        state.budget.used_tokens += r_tokens;
                        query_text = parse_search_query_from_json(&retry_json);
                    }
                }
                if query_text.is_empty() {
                    let prompt_ascii = extract_ascii_keywords(&state.prompt);
                    query_text = if prompt_ascii.is_empty() {
                        state.prompt.clone()
                    } else {
                        prompt_ascii
                    };
                }

                println!("  [WelkinCatch] 正在捕获文献（关键词: \"{}\"）...", query_text);
                let mut cards = self.catcher.catch_papers(&query_text, 3).await?;

                for (i, card) in cards.iter_mut().enumerate() {
                    if !card.extracted_text.is_empty() {
                        println!("    [Qwen 深度阅读] 正在提炼本地 PDF 卡片: {} ...", card.title);
                        let digest_sys = "你是学术文献分析专家。根据论文正文提取真实标题、作者列表、发表年份及核心研究结论（中文总结）。严格输出 JSON：{\"real_title\": \"...\", \"authors\": [\"Author1\"], \"year\": 2026, \"key_findings\": \"核心方法与结论\"}";
                        let snippet: String = card.extracted_text.chars().take(4500).collect();
                        let (digest_json, d_tokens) = self.llm.chat_json(digest_sys, &snippet).await?;
                        state.budget.used_tokens += d_tokens;

                        if let Ok(digest) = serde_json::from_str::<PdfDigestResp>(&digest_json) {
                            card.title = digest.real_title;
                            if !digest.authors.is_empty() { card.authors = digest.authors; }
                            if digest.year.is_some() { card.year = digest.year; }
                            card.summary = Some(digest.key_findings);
                            card.bibtex = format!(
                                "@article{{welkin_local_{},\n  title = {{{}}},\n  author = {{{}}},\n  year = {{{}}},\n  howpublished = {{Local PDF}}\n}}",
                                i + 1, card.title, card.authors.join(" and "), card.year.unwrap_or(2026)
                            );
                        }
                    }
                    let year_str = card.year.map(|y| y.to_string()).unwrap_or_else(|| "Unknown".to_string());
                    println!("    -> 捕获真实文献: {} ({})", card.title, year_str);
                    state.paper_cards.push(serde_json::to_value(&*card)?);
                }
                Ok(serde_json::to_string_pretty(&cards)?)
            }
            WorkerType::DockerSandbox => {
                let run_scope = format!("{}/{}", state.task_id, task.id);
                let run_dir = self.sandbox.prepare_run_dir(&run_scope)?;
                let src_dir = run_dir.join("papers_src");
                if src_dir.exists() {
                    let _ = fs::remove_dir_all(&src_dir);
                }
                fs::create_dir_all(&src_dir).context("创建沙盒论文缓存目录失败")?;

                let mut manifest = Vec::new();
                for (idx, card) in state.paper_cards.iter().take(4).enumerate() {
                    let title = card["title"].as_str().unwrap_or("Untitled").to_string();
                    let source = card["source"].as_str().unwrap_or("").to_string();
                    let filename = format!("paper_{}.pdf", idx + 1);
                    let dest = src_dir.join(&filename);

                    let mut saved = false;
                    if let Some(local_path) = source.strip_prefix("local_pdf:") {
                        if fs::copy(local_path, &dest).is_ok() {
                            saved = true;
                        }
                    } else if let Some(pdf_url) = card["pdf_url"].as_str() {
                        println!("  [WelkinCatch PDF] 正在下载论文原文用于沙盒摘图: {} ...", pdf_url);
                        match self.catcher.download_pdf_to(pdf_url, &dest).await {
                            Ok(bytes) => {
                                println!("    -> 已缓存 PDF ({} KB): {}", bytes / 1024, filename);
                                saved = true;
                            }
                            Err(e) => {
                                println!("    -> 下载论文 PDF 失败 ({pdf_url}): {e}");
                            }
                        }
                    }

                    if saved {
                        manifest.push(json!({
                            "file": filename,
                            "title": title,
                            "source": source,
                        }));
                    }
                }

                fs::write(
                    src_dir.join("manifest.json"),
                    serde_json::to_string_pretty(&manifest)?,
                )?;

                let py_code = build_pdf_figure_extractor_python();
                let remaining_secs = state
                    .budget
                    .max_docker_secs
                    .saturating_sub(state.budget.used_docker_secs)
                    .clamp(5, 120);

                let started = Instant::now();
                let sb_res = self
                    .sandbox
                    .run_python_experiment_with_timeout(&run_scope, &py_code, remaining_secs)
                    .await?;
                println!(
                    "    [WelkinSandbox 摘图完毕] 模式: {} | 退出码: {} | 产出: {:?}",
                    sb_res.mode, sb_res.exit_code, sb_res.generated_files
                );
                if !sb_res.stderr.trim().is_empty() {
                    let stderr_preview: String = sb_res.stderr.trim().chars().take(300).collect();
                    println!("    [WelkinSandbox 日志] {}", stderr_preview);
                }

                let elapsed_secs = started.elapsed().as_millis().div_ceil(1000) as u64;
                state.budget.used_docker_secs += elapsed_secs.max(1);

                for f in &sb_res.generated_files {
                    if !state.artifacts.contains(f) {
                        state.artifacts.push(f.clone());
                    }
                }
                Ok(serde_json::to_string_pretty(&sb_res)?)
            }
        }
    }
    async fn run_verifier(&self, task: &SubTask, output: &str, state: &mut ResearchState) -> Result<VerifyVerdict> {
        if output.trim().is_empty() || output.trim() == "{}" {
            return Ok(VerifyVerdict { passed: false, feedback: "执行器未产出有效数据".to_string() });
        }
        if task.worker == WorkerType::LiteratureEngine {
            if state.paper_cards.is_empty() {
                return Ok(VerifyVerdict { passed: false, feedback: "未捕获到任何文献卡片".to_string() });
            }
            let valid_cards = state.paper_cards.iter().all(|c| {
                !c["title"].as_str().unwrap_or("").trim().is_empty()
                    && !c["bibtex"].as_str().unwrap_or("").trim().is_empty()
            });
            if !valid_cards {
                return Ok(VerifyVerdict { passed: false, feedback: "文献卡片缺少标题或 BibTeX 引用信息".to_string() });
            }
            return Ok(VerifyVerdict {
                passed: true,
                feedback: format!("WelkinCatch 已确认 {} 篇带 BibTeX 的文献卡片", state.paper_cards.len()),
            });
        }
        if task.worker == WorkerType::DockerSandbox {
            let Ok(sb) = serde_json::from_str::<SandboxResult>(output) else {
                return Ok(VerifyVerdict { passed: false, feedback: "沙盒输出结构无法解析".to_string() });
            };
            if sb.timed_out || sb.exit_code != 0 {
                return Ok(VerifyVerdict {
                    passed: false,
                    feedback: format!("沙盒运行失败 (exit_code={}): {}", sb.exit_code, sb.stderr.chars().take(200).collect::<String>()),
                });
            }
            let has_json = sb.generated_files.iter().any(|p| p.ends_with(".json"));
            let has_png = sb.generated_files.iter().any(|p| p.ends_with(".png"));
            if !has_json || !has_png {
                return Ok(VerifyVerdict {
                    passed: false,
                    feedback: format!("沙盒缺少必要产物（需要 .json 指标与 .png 图表），当前仅产出: {:?}", sb.generated_files),
                });
            }
            for artifact in &sb.generated_files {
                let path = Path::new(artifact);
                if artifact.ends_with(".json") {
                    let Ok(raw) = fs::read_to_string(path) else {
                        return Ok(VerifyVerdict { passed: false, feedback: format!("无法读取指标文件: {artifact}") });
                    };
                    if serde_json::from_str::<serde_json::Value>(&raw).is_err() {
                        return Ok(VerifyVerdict { passed: false, feedback: format!("指标文件不是合法 JSON: {artifact}") });
                    }
                } else if artifact.ends_with(".png") {
                    let Ok(bytes) = fs::read(path) else {
                        return Ok(VerifyVerdict { passed: false, feedback: format!("无法读取图表文件: {artifact}") });
                    };
                    if !bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
                        return Ok(VerifyVerdict { passed: false, feedback: format!("图表文件非有效 PNG 格式: {artifact}") });
                    }
                }
            }
            return Ok(VerifyVerdict {
                passed: true,
                feedback: format!("WelkinSandbox ({}) 已校验产出 {} 个有效实验文件: {:?}", sb.mode, sb.generated_files.len(), sb.generated_files),
            });
        }
        Ok(VerifyVerdict { passed: true, feedback: "校验通过".to_string() })
    }
}

fn parse_search_query_from_json(raw_json: &str) -> String {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return extract_ascii_keywords(raw_json);
    };
    for key in ["query", "keywords", "search_query"] {
        if let Some(s) = val[key].as_str() {
            let cleaned = extract_ascii_keywords(s);
            if !cleaned.is_empty() {
                return cleaned;
            }
        } else if let Some(arr) = val[key].as_array() {
            let joined: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
            let cleaned = extract_ascii_keywords(&joined.join(" "));
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }
    String::new()
}

fn extract_ascii_keywords(text: &str) -> String {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
        .map(str::trim)
        .filter(|w| w.len() >= 2)
        .take(4)
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_pdf_figure_extractor_python() -> String {
    r#"import io
import json
import re
import sys
from pathlib import Path
import fitz
from PIL import Image, ImageStat

FIG_RE = re.compile(r'^(?:Figure|Fig\.|FIG\.|图)\s*\d+[:.\s]', re.IGNORECASE)

def clean_text(s):
    return ' '.join((s or '').split())

def find_caption_near(blocks, y_ref):
    best = ''
    best_dist = 1e9
    for b in blocks:
        if len(b) < 5:
            continue
        txt = clean_text(b[4])
        if FIG_RE.match(txt):
            dist = abs(b[1] - y_ref)
            if dist < best_dist:
                best_dist = dist
                best = txt[:220]
    return best

def main():
    src_dir = Path('papers_src')
    manifest_path = src_dir / 'manifest.json'
    manifest = json.loads(manifest_path.read_text(encoding='utf-8')) if manifest_path.exists() else []

    if not manifest:
        metrics = {'mode': 'paper_figure_extraction', 'source_pdfs': [], 'figure_count': 0, 'figures': []}
        Path('metrics.json').write_text(json.dumps(metrics, indent=2, ensure_ascii=False), encoding='utf-8')
        print('未获取到可摘取图像的论文 PDF（请检查网络连接或将相关 PDF 放入 papers/ 目录）', file=sys.stderr)
        sys.exit(1)

    figures = []
    source_pdfs = []
    max_total = 4

    for item in manifest:
        pdf_path = src_dir / item['file']
        if not pdf_path.exists():
            continue
        paper_title = item.get('title') or pdf_path.stem
        source_pdfs.append({'file': item['file'], 'title': paper_title, 'source': item.get('source', '')})

        doc = fitz.open(str(pdf_path))
        paper_figs = 0
        seen_xrefs = set()
        scan_pages = min(12, len(doc))

        # 1. 优先摘取 PDF 内嵌位图图像
        for page_idx in range(scan_pages):
            if len(figures) >= max_total or paper_figs >= 2:
                break
            page = doc[page_idx]
            blocks = page.get_text('blocks')
            for img_info in page.get_images(full=True):
                if len(figures) >= max_total or paper_figs >= 2:
                    break
                xref = img_info[0]
                if xref in seen_xrefs:
                    continue
                seen_xrefs.add(xref)
                try:
                    extracted = doc.extract_image(xref)
                    raw_bytes = extracted.get('image', b'')
                    if len(raw_bytes) < 2048:
                        continue
                    im = Image.open(io.BytesIO(raw_bytes))
                    w, h = im.size
                    if w < 180 or h < 140:
                        continue
                    stat = ImageStat.Stat(im.convert('RGB'))
                    if sum(stat.stddev) < 4.5:
                        continue
                    out_name = f'figure_{len(figures) + 1}.png'
                    im.convert('RGB').save(out_name, format='PNG')

                    caption = ''
                    try:
                        rects = page.get_image_rects(xref)
                        if rects:
                            caption = find_caption_near(blocks, rects[0].y1)
                    except Exception:
                        pass

                    figures.append({
                        'file': out_name,
                        'paper_title': paper_title,
                        'page': page_idx + 1,
                        'kind': 'embedded_image',
                        'width': w,
                        'height': h,
                        'caption': caption,
                    })
                    paper_figs += 1
                except Exception:
                    continue

        # 2. 若论文插图主要是矢量图形（如 LaTeX TikZ / PDF 矢量图），按 Figure 图注区域精准裁剪渲染
        if paper_figs < 2 and len(figures) < max_total:
            for page_idx in range(scan_pages):
                if len(figures) >= max_total or paper_figs >= 2:
                    break
                page = doc[page_idx]
                blocks = page.get_text('blocks')
                drawings = page.get_drawings()
                for b in blocks:
                    if len(figures) >= max_total or paper_figs >= 2:
                        break
                    if len(b) < 5:
                        continue
                    txt = clean_text(b[4])
                    if not FIG_RE.match(txt):
                        continue
                    x0, y0, x1, y1 = b[0], b[1], b[2], b[3]
                    band_top = max(page.rect.y0 + 20, y0 - page.rect.height * 0.45)
                    cand_rects = [
                        d['rect'] for d in drawings
                        if d.get('rect') and d['rect'].y1 <= y0 + 4 and d['rect'].y0 >= band_top
                        and (d['rect'].width > 8 or d['rect'].height > 8)
                    ]
                    if cand_rects:
                        rx0 = max(page.rect.x0 + 18, min(r.x0 for r in cand_rects) - 14)
                        ry0 = max(page.rect.y0 + 18, min(r.y0 for r in cand_rects) - 14)
                        rx1 = min(page.rect.x1 - 18, max(max(r.x1 for r in cand_rects), x1) + 14)
                        ry1 = min(page.rect.y1 - 18, y1 + 10)
                    else:
                        rx0 = page.rect.x0 + 28
                        ry0 = max(page.rect.y0 + 24, y0 - page.rect.height * 0.34)
                        rx1 = page.rect.x1 - 28
                        ry1 = min(page.rect.y1 - 18, y1 + 10)

                    if rx1 - rx0 < 120 or ry1 - ry0 < 90:
                        continue
                    clip = fitz.Rect(rx0, ry0, rx1, ry1)
                    pix = page.get_pixmap(dpi=180, clip=clip, alpha=False)
                    if pix.width < 200 or pix.height < 120:
                        continue
                    out_name = f'figure_{len(figures) + 1}.png'
                    pix.save(out_name)
                    figures.append({
                        'file': out_name,
                        'paper_title': paper_title,
                        'page': page_idx + 1,
                        'kind': 'vector_figure_crop',
                        'width': pix.width,
                        'height': pix.height,
                        'caption': txt[:220],
                    })
                    paper_figs += 1

        # 3. 若整篇论文均为纯公式/文字且无 Figure 插图，则摘取第 1 页原文核心视图作为证据快照
        if paper_figs == 0 and len(figures) < max_total and len(doc) > 0:
            page = doc[0]
            pix = page.get_pixmap(dpi=150, alpha=False)
            out_name = f'figure_{len(figures) + 1}.png'
            pix.save(out_name)
            figures.append({
                'file': out_name,
                'paper_title': paper_title,
                'page': 1,
                'kind': 'page_preview',
                'width': pix.width,
                'height': pix.height,
                'caption': '论文原文首页视图（原文无独立插图）',
            })

    metrics = {
        'mode': 'paper_figure_extraction',
        'source_pdfs': source_pdfs,
        'figure_count': len(figures),
        'figures': figures,
    }
    Path('metrics.json').write_text(json.dumps(metrics, indent=2, ensure_ascii=False), encoding='utf-8')
    if not figures:
        print('未能从论文 PDF 中提取到有效图像', file=sys.stderr)
        sys.exit(1)

if __name__ == '__main__':
    main()
"#.to_string()
}

fn extract_bibtex_key(bibtex: &str) -> Option<&str> {
    let start = bibtex.find('{')? + 1;
    let rest = &bibtex[start..];
    let end = rest.find(',')?;
    let key = rest[..end].trim();
    if key.is_empty() { None } else { Some(key) }
}

fn escape_tex(s: &str) -> String {
    s.replace('&', "\\&").replace('%', "\\%").replace('#', "\\#").replace('_', "\\_")
}

fn recover_json_corrupted_tex(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (idx, &ch) in chars.iter().enumerate() {
        let rest: String = chars[idx + 1..].iter().take(8).collect();
        match ch {
            '\t' => {
                if ["ext", "ab", "op", "itle", "oday"].iter().any(|p| rest.starts_with(p)) {
                    out.push_str("\\t");
                } else {
                    out.push(' ');
                }
            }
            '\r' => {
                if ["ef", "ight"].iter().any(|p| rest.starts_with(p)) {
                    out.push_str("\\r");
                }
            }
            '\x08' => {
                if ["egin", "ib", "old"].iter().any(|p| rest.starts_with(p)) {
                    out.push_str("\\b");
                }
            }
            '\x0c' => {
                if ["rac", "igure", "ootnote"].iter().any(|p| rest.starts_with(p)) {
                    out.push_str("\\f");
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn sanitize_tex(s: &str) -> String {
    // 恢复 JSON 单反斜杠被解析为控制字符的 LaTeX 命令（如 \t -> \textcite, \r -> \ref），并保护引用键内的下划线不被转义
    let cleaned = recover_json_corrupted_tex(s);
    let mut out = String::with_capacity(cleaned.len());
    let chars: Vec<char> = cleaned.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let rest: String = chars[i..].iter().collect();
        let verbatim_cmd = [
            "\\cite{",
            "\\textcite{",
            "\\parencite{",
            "\\ref{",
            "\\eqref{",
            "\\label{",
            "\\url{",
            "\\href{",
        ]
        .into_iter()
        .find(|cmd| rest.starts_with(cmd));

        if let Some(cmd) = verbatim_cmd {
            out.push_str(cmd);
            i += cmd.chars().count();
            let mut depth = 1usize;
            while i < chars.len() && depth > 0 {
                let c = chars[i];
                if c == '{' {
                    depth += 1;
                } else if c == '}' {
                    depth -= 1;
                }
                out.push(c);
                i += 1;
            }
            continue;
        }

        let prev_is_slash = i > 0 && chars[i - 1] == '\\';
        match chars[i] {
            '%' | '_' | '#' | '&' if !prev_is_slash => {
                out.push('\\');
                out.push(chars[i]);
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_tex_preserves_cite_underscores() {
        let input = "准确率达 94.2%，详见\\cite{welkin_local_1}与 A_B 测试 & 对比。";
        let output = sanitize_tex(input);
        assert!(output.contains("\\cite{welkin_local_1}"));
        assert!(output.contains("94.2\\%"));
        assert!(output.contains("A\\_B"));
        assert!(output.contains("\\&"));
    }

    #[test]
    fn test_sanitize_tex_strips_stray_cr() {
        let input = "引用\refcite{welkin_local_1}";
        let output = sanitize_tex(input);
        assert!(!output.contains('\r'));
        assert!(output.contains("\\ref"));
    }

    #[test]
    fn test_sanitize_tex_recovers_tab_textcite_and_preserves_underscores() {
        let input = "文献综述（\textcite{welkin_local_1}）表明准确率达 94.2%。";
        let output = sanitize_tex(input);
        assert!(!output.contains('\t'));
        assert!(output.contains("\\textcite{welkin_local_1}"));
        assert!(output.contains("94.2\\%"));
    }

    #[tokio::test]
    async fn test_verifier_validates_sandbox_artifacts() {
        let orch = Orchestrator::new("http://localhost:11434", "qwen2.5:3b");
        let mut state = ResearchState::new("t-verify", "prompt", vec![]);
        let task = SubTask {
            id: "step-2".to_string(),
            description: "run".to_string(),
            worker: WorkerType::DockerSandbox,
            status: TaskStatus::Verifying,
            retry_count: 0,
            output_summary: None,
        };

        let temp_dir = std::env::temp_dir().join("welkin_verifier_test");
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();
        let json_path = temp_dir.join("metrics.json");
        let png_path = temp_dir.join("benchmark.png");
        fs::write(&json_path, "{\"ok\": true}").unwrap();
        fs::write(&png_path, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00]).unwrap();

        let ok_res = SandboxResult {
            mode: "docker_container".to_string(),
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
            generated_files: vec![
                json_path.to_string_lossy().to_string(),
                png_path.to_string_lossy().to_string(),
            ],
            timed_out: false,
        };
        let verdict = orch
            .run_verifier(&task, &serde_json::to_string(&ok_res).unwrap(), &mut state)
            .await
            .unwrap();
        assert!(verdict.passed, "expected valid artifacts to pass: {}", verdict.feedback);

        // 破坏 PNG 魔数应校验失败
        fs::write(&png_path, b"not-a-png").unwrap();
        let bad_verdict = orch
            .run_verifier(&task, &serde_json::to_string(&ok_res).unwrap(), &mut state)
            .await
            .unwrap();
        assert!(!bad_verdict.passed);
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_extract_bibtex_key() {
        let bib = "@article{welkin_local_1,\n  title = {Test}\n}";
        assert_eq!(extract_bibtex_key(bib), Some("welkin_local_1"));
        assert_eq!(extract_bibtex_key("invalid"), None);
    }

    #[test]
    fn test_approve_all_waiting() {
        let mut state = ResearchState::new("t1", "prompt", vec![]);
        state.plan.push(SubTask {
            id: "step-2".to_string(),
            description: "run".to_string(),
            worker: WorkerType::DockerSandbox,
            status: TaskStatus::AwaitingApproval { reason: "gate".to_string() },
            retry_count: 0,
            output_summary: None,
        });
        Orchestrator::approve_all_waiting(&mut state);
        assert_eq!(state.plan[0].status, TaskStatus::Approved);
        assert!(state.verify_ledger_integrity());
    }

    #[test]
    fn test_parse_search_query_from_json_handles_variants() {
        assert_eq!(
            parse_search_query_from_json(r#"{"query": "decentralized foreign exchange"}"#),
            "decentralized foreign exchange"
        );
        assert_eq!(
            parse_search_query_from_json(r#"{"keywords": ["foreign", "exchange", "decentralization"]}"#),
            "foreign exchange decentralization"
        );
        assert_eq!(
            parse_search_query_from_json(r#"{"query": "纯中文"}"#),
            ""
        );
    }

    #[test]
    fn test_extract_ascii_keywords_from_mixed_prompt() {
        assert_eq!(
            extract_ascii_keywords("Transformer Architecture介绍"),
            "Transformer Architecture"
        );
    }

    #[test]
    fn test_pdf_figure_extractor_script_uses_pymupdf_and_manifest() {
        let py = build_pdf_figure_extractor_python();
        assert!(py.contains("import fitz"));
        assert!(py.contains("papers_src"));
        assert!(py.contains("manifest.json"));
        assert!(py.contains("metrics.json"));
        assert!(py.contains("embedded_image"));
        assert!(py.contains("vector_figure_crop"));
    }
}
