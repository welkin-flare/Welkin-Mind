use anyhow::Result;
use welkin_core::ResearchState;
use welkin_orchestrator::{Orchestrator, StepOutcome};

#[tokio::main]
async fn main() -> Result<()> {
    println!("=== Welkin-Mind Orchestrator (Rust + Qwen2.5:3b) 启动 ===");

    // 1. 初始化研究状态与本地 Ollama 编排器（若已创建 welkin-worker 也可把模型名改为 "welkin-worker"）
    let mut state = ResearchState::new(
        "exp-2026-001",
        "对比小参数模型（3B）与大模型在结构化科研文献提取中的准确率与延迟差异",
        vec![],
    );
    let orchestrator = Orchestrator::new("http://localhost:11434", "qwen2.5:3b");

    // 2. 驱动状态机循环
    loop {
        match orchestrator.step(&mut state).await? {
            StepOutcome::Continue => {
                println!(
                    "[步数 {}/{}] 已消耗 Tokens: {}",
                    state.budget.current_step, state.budget.max_steps, state.budget.used_tokens
                );
            }
            StepOutcome::PausedForHuman { reason } => {
                println!("\n[Human-in-Loop 审批门控触发] 原因: {reason}");
                for task in &state.plan {
                    println!("  - [{}] ({:?}) {}", task.id, task.worker, task.description);
                }
                println!(">>> 模拟用户在 Workbench 点击【批准执行】...\n");
                Orchestrator::approve_all_waiting(&mut state);
            }
            StepOutcome::Completed => {
                println!("\n=== 所有研究任务已完成！ ===");
                break;
            }
        }
    }

    // 3. 审计防篡改 Trace 账本完整性
    println!(
        "Trace 账本条目数: {} | SHA-256 哈希链完整性校验: {}",
        state.trace_ledger.len(),
        if state.verify_ledger_integrity() { "通过 (未被篡改)" } else { "警告：发现篡改！" }
    );

    Ok(())
}
