use anyhow::Result;
use std::fs;
use welkin_core::ResearchState;
use welkin_orchestrator::{Orchestrator, StepOutcome};

#[tokio::main]
async fn main() -> Result<()> {
    println!("=== Welkin-Mind Orchestrator (Rust + Qwen2.5:3b + WelkinCatch) 启动 ===");

    let mut state = ResearchState::new(
        "exp-2026-001",
        "对比小参数语言模型与大模型在科研文献信息提取中的准确率与延迟差异",
        vec![],
    );
    let orchestrator = Orchestrator::new("http://localhost:11434", "qwen2.5:3b");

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
                println!("\n=== 所有研究子任务已完成，正在合成 LaTeX 科研报告... ===");
                break;
            }
        }
    }

    // 1. 生成可编译的学术风格 LaTeX 工程源码
    let latex_source = orchestrator.synthesize_latex_report(&mut state).await?;

    // 2. 导出全套交付物到 output/ 目录
    fs::create_dir_all("output")?;
    let mut all_bibtex = String::new();
    for card in &state.paper_cards {
        if let Some(bib) = card["bibtex"].as_str() {
            all_bibtex.push_str(bib);
            all_bibtex.push_str("\n\n");
        }
    }
    fs::write("output/references.bib", &all_bibtex)?;
    fs::write("output/report.tex", &latex_source)?;
    fs::write("output/trace_ledger.json", serde_json::to_string_pretty(&state)?)?;

    println!(
        "\n捕获独立文献数: {} | Trace 账本条目数: {} | SHA-256 完整性校验: {}",
        state.paper_cards.len(),
        state.trace_ledger.len(),
        if state.verify_ledger_integrity() { "通过 (未被篡改)" } else { "警告：发现篡改！" }
    );
    println!("交付物已全部导出至 output/ 目录：");
    println!("  1. output/report.tex       (LaTeX 科研报告源码，支持 xelatex 编译)");
    println!("  2. output/references.bib   (真实文献 BibTeX 引用库)");
    println!("  3. output/trace_ledger.json (SHA-256 防篡改执行轨迹账本)");

    Ok(())
}
