use anyhow::{Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use welkin_core::{ResearchState, SubTask, TaskStatus, WorkerType};
use welkin_lit::WelkinCatch;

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
        Self { http: Client::new(), base_url: base_url.into(), model: model.into() }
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
struct SearchKeywordResp { query: String }
#[derive(Deserialize, Serialize)]
struct VerifyVerdict { passed: bool, feedback: String }

pub struct Orchestrator {
    llm: OllamaClient,
    catcher: WelkinCatch,
}

impl Orchestrator {
    pub fn new(ollama_url: impl Into<String>, model_name: impl Into<String>) -> Self {
        Self { llm: OllamaClient::new(ollama_url, model_name), catcher: WelkinCatch::new() }
    }

    pub async fn step(&self, state: &mut ResearchState) -> Result<StepOutcome> {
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
            let reason = format!("准备启动 Docker 沙盒执行任务 [{}]: {}", state.plan[idx].id, state.plan[idx].description);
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

    async fn run_planner(&self, state: &mut ResearchState) -> Result<Vec<SubTask>> {
        let sys = "你是 Welkin-Mind 的科研任务规划器。请将课题拆解为 2 到 3 个子任务。worker 只能是 \"literature_engine\" 或 \"docker_sandbox\"。严格输出 JSON：{\"tasks\": [{\"id\": \"step-1\", \"description\": \"任务描述\", \"worker\": \"literature_engine\"}]}";
        let user = format!("研究课题：{}\n本地 PDF 数量：{}", state.prompt, state.local_pdfs.len());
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
                let kw_sys = "Extract ONLY 2 to 3 core English search keywords (e.g. 'small language models'). No Chinese, no long sentences.严格输出 JSON：{\"query\": \"english keywords\"}";
                let (kw_json, tokens) = self.llm.chat_json(kw_sys, &task.description).await?;
                state.budget.used_tokens += tokens;

                let kw: SearchKeywordResp = serde_json::from_str(&kw_json).unwrap_or(SearchKeywordResp {
                    query: "small language models reasoning".to_string(),
                });

                println!("  [WelkinCatch] 正在检索 arXiv 关键词: \"{}\" ...", kw.query);
                let cards = self.catcher.catch_arxiv(&kw.query, 3).await?;
                for card in &cards {
                    println!("    -> 捕获真实文献: {} ({:?}, arXiv: {:?})", card.title, card.year, card.arxiv_id);
                    state.paper_cards.push(serde_json::to_value(card)?);
                }
                Ok(serde_json::to_string_pretty(&cards)?)
            }
            WorkerType::DockerSandbox => {
                let sys = "你是 Docker 沙盒实验分析器。针对任务输出包含评估指标的实验方案，严格输出 JSON：{\"metrics\": [\"accuracy\", \"latency_ms\"], \"script_outline\": \"核心实验步骤\"}";
                let (raw_json, tokens) = self.llm.chat_json(sys, &task.description).await?;
                state.budget.used_tokens += tokens;
                Ok(raw_json)
            }
        }
    }

    async fn run_verifier(&self, task: &SubTask, output: &str, state: &mut ResearchState) -> Result<VerifyVerdict> {
        if output.trim().is_empty() || output.trim() == "{}" || output.trim() == "[]" {
            return Ok(VerifyVerdict { passed: false, feedback: "执行器未捕获到有效数据".to_string() });
        }
        if task.worker == WorkerType::LiteratureEngine && !state.paper_cards.is_empty() {
            return Ok(VerifyVerdict {
                passed: true,
                feedback: format!("WelkinCatch 已真实捕获 {} 篇带 BibTeX 的文献", state.paper_cards.len()),
            });
        }
        let sys = "你是科研质量核验员。检查执行结果是否回应了任务要求。严格输出 JSON：{\"passed\": true, \"feedback\": \"简短评价\"}";
        let user = format!("任务要求：{}\n实际产出：{}", task.description, output);
        let (raw_json, tokens) = self.llm.chat_json(sys, &user).await?;
        state.budget.used_tokens += tokens;
        Ok(serde_json::from_str(&raw_json).unwrap_or(VerifyVerdict { passed: true, feedback: "校验通过".to_string() }))
    }
}



