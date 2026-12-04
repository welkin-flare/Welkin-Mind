use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 任务执行的路由目标：对应架构图中的 2 号与 3 号引擎
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkerType {
    LiteratureEngine, // 文献与证据引擎（arXiv / OpenAlex / 本地 PDF 解析）
    DockerSandbox,    // Docker 隔离沙盒执行器（Python / Bash 实验）
}

/// 子任务状态流转（编译期类型安全）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    AwaitingApproval { reason: String }, // Human-in-Loop 人工审批门控
    Approved,                            // 人工已批准，等待执行
    Running,
    Verifying,
    Done,
    Failed { error: String },
}

/// 单个研究子任务节点
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubTask {
    pub id: String,
    pub description: String,
    pub worker: WorkerType,
    pub status: TaskStatus,
    pub retry_count: u8,
    pub output_summary: Option<String>,
}

/// 三重预算控制器（防止局部小模型陷入死循环或资源耗尽）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Budget {
    pub max_tokens: u64,
    pub used_tokens: u64,
    pub max_docker_secs: u64,
    pub used_docker_secs: u64,
    pub max_steps: u32,
    pub current_step: u32,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_tokens: 100_000,
            used_tokens: 0,
            max_docker_secs: 600,
            used_docker_secs: 0,
            max_steps: 20,
            current_step: 0,
        }
    }
}

impl Budget {
    /// 检查是否触发预算熔断
    pub fn check_exceeded(&self) -> Option<&'static str> {
        if self.used_tokens >= self.max_tokens {
            Some("Token 预算已达上限")
        } else if self.used_docker_secs >= self.max_docker_secs {
            Some("Docker 沙盒运行时长已达上限")
        } else if self.current_step >= self.max_steps {
            Some("最大编排迭代步数已达上限")
        } else {
            None
        }
    }
}

/// 不可篡改 Trace 账本条目（前向 SHA-256 哈希链）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceEntry {
    pub seq: u64,
    pub timestamp: i64,
    pub event_type: String,
    pub payload: serde_json::Value,
    pub prev_hash: String,
    pub hash: String,
}

impl TraceEntry {
    fn compute_hash(
        seq: u64,
        timestamp: i64,
        event_type: &str,
        payload: &serde_json::Value,
        prev_hash: &str,
    ) -> String {
        let canonical = format!("{seq}|{timestamp}|{event_type}|{payload}|{prev_hash}");
        hex::encode(Sha256::digest(canonical.as_bytes()))
    }
}

/// 全局研究任务状态快照（支持随时持久化与 Workbench 回放）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResearchState {
    pub task_id: String,
    pub prompt: String,
    pub local_pdfs: Vec<String>,
    pub plan: Vec<SubTask>,
    pub paper_cards: Vec<serde_json::Value>,
    pub artifacts: Vec<String>,
    pub budget: Budget,
    pub trace_ledger: Vec<TraceEntry>,
}

impl ResearchState {
    pub fn new(task_id: impl Into<String>, prompt: impl Into<String>, local_pdfs: Vec<String>) -> Self {
        let mut state = Self {
            task_id: task_id.into(),
            prompt: prompt.into(),
            local_pdfs,
            plan: Vec::new(),
            paper_cards: Vec::new(),
            artifacts: Vec::new(),
            budget: Budget::default(),
            trace_ledger: Vec::new(),
        };
        state.append_trace(
            "TASK_INITIALIZED",
            serde_json::json!({ "prompt": state.prompt, "pdfs": state.local_pdfs }),
        );
        state
    }

    /// 向不可篡改账本追加一条事件记录
    pub fn append_trace(&mut self, event_type: &str, payload: serde_json::Value) {
        let prev_hash = self
            .trace_ledger
            .last()
            .map(|e| e.hash.clone())
            .unwrap_or_else(|| "GENESIS".to_string());
        let seq = self.trace_ledger.len() as u64 + 1;
        let timestamp = Utc::now().timestamp();
        let hash = TraceEntry::compute_hash(seq, timestamp, event_type, &payload, &prev_hash);

        self.trace_ledger.push(TraceEntry {
            seq,
            timestamp,
            event_type: event_type.to_string(),
            payload,
            prev_hash,
            hash,
        });
    }

    /// 校验整条 Trace 账本是否被篡改（供 Workbench 回放审计使用）
    pub fn verify_ledger_integrity(&self) -> bool {
        let mut expected_prev = "GENESIS".to_string();
        for (idx, entry) in self.trace_ledger.iter().enumerate() {
            if entry.seq != idx as u64 + 1 || entry.prev_hash != expected_prev {
                return false;
            }
            let recomputed = TraceEntry::compute_hash(
                entry.seq,
                entry.timestamp,
                &entry.event_type,
                &entry.payload,
                &entry.prev_hash,
            );
            if entry.hash != recomputed {
                return false;
            }
            expected_prev = entry.hash.clone();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_trace_ledger_tamper_detection() {
        let mut state = ResearchState::new("task-001", "探索小参数模型在科研推理中的表现", vec![]);
        state.append_trace("PLAN_STEP", serde_json::json!({ "step": 1 }));
        assert!(state.verify_ledger_integrity());

        // 模拟有人恶意篡改中间日志内容
        state.trace_ledger[1].payload = serde_json::json!({ "step": 999 });
        assert!(!state.verify_ledger_integrity());
    }

    #[test]
    fn test_budget_check_exceeded() {
        let mut budget = Budget::default();
        assert!(budget.check_exceeded().is_none());
        budget.current_step = budget.max_steps;
        assert!(budget.check_exceeded().is_some());
    }
}
