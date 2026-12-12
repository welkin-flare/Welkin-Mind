mod math;

use anyhow::Result;
use axum::{
    extract::State,
    http::StatusCode,
    response::Html,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use tokio::sync::Mutex;
use tower_http::services::ServeDir;
use welkin_core::ResearchState;
use welkin_orchestrator::{list_local_pdfs, Orchestrator, SandboxDiagnostics, StepOutcome};

#[derive(Serialize, Deserialize)]
struct PersistedSession {
    state: Option<ResearchState>,
    paused_reason: Option<String>,
    latex_report: Option<String>,
}

struct AppStore {
    orchestrator: Arc<Orchestrator>,
    state: Option<ResearchState>,
    paused_reason: Option<String>,
    latex_report: Option<String>,
    run_generation: u64,
    sandbox_status: Option<SandboxDiagnostics>,
    local_pdfs: Vec<String>,
}

type SharedStore = Arc<Mutex<AppStore>>;

#[derive(Deserialize)]
struct StartReq {
    prompt: String,
}

#[derive(Serialize)]
struct StatusResp {
    state: Option<ResearchState>,
    paused_reason: Option<String>,
    latex_report: Option<String>,
    ledger_valid: bool,
    sandbox_status: Option<SandboxDiagnostics>,
    local_pdfs: Vec<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    fs::create_dir_all("output")?;
    let ollama_url = env::var("OLLAMA_URL").unwrap_or_else(|_| "http://localhost:11434".to_string());
    let ollama_model = env::var("OLLAMA_MODEL").unwrap_or_else(|_| "qwen2.5:3b".to_string());
    let orchestrator = Arc::new(Orchestrator::new(ollama_url, ollama_model));
    let initial_sandbox_status = orchestrator.sandbox_status().await;
    let restored = load_persisted_session();
    init_task_counter(restored.as_ref().and_then(|r| r.state.as_ref()));

    let store: SharedStore = Arc::new(Mutex::new(AppStore {
        orchestrator,
        state: restored.as_ref().and_then(|r| r.state.clone()),
        paused_reason: restored.as_ref().and_then(|r| r.paused_reason.clone()),
        latex_report: restored.and_then(|r| r.latex_report),
        run_generation: 0,
        sandbox_status: Some(initial_sandbox_status.clone()),
        local_pdfs: list_local_pdfs("papers"),
    }));

    let api_router = Router::new()
        .route("/api/math/verify", post(math::verify))
        .route("/api/math/suggest", post(math::suggest))
        .route("/api/skills", get(math::skills))
        .route("/api/start", post(api_start))
        .route("/api/approve", post(api_approve))
        .route("/api/status", get(api_status))
        .route("/api/sandbox/refresh", post(api_refresh_sandbox))
        .route("/api/sandbox/prepare", post(api_prepare_sandbox))
        .nest_service("/output", ServeDir::new("output"))
        .nest_service("/papers", ServeDir::new("papers"));

    let has_vue_dist = Path::new("frontend/dist/index.html").exists();
    let app = if has_vue_dist {
        api_router
            .fallback_service(ServeDir::new("frontend/dist"))
            .with_state(store)
    } else {
        api_router
            .route("/", get(serve_workbench))
            .with_state(store)
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
    println!("==========================================================");
    println!("  Welkin-Mind Workbench 已启动！");
    println!("  请在浏览器打开: http://localhost:3000");
    if initial_sandbox_status.ready {
        println!("  [沙盒状态] 就绪: {}", initial_sandbox_status.message);
    } else {
        println!("  [沙盒门禁] 未就绪: {}", initial_sandbox_status.message);
        println!("  提示: 必须先启动 Docker 并构建沙盒镜像后才可执行研究任务。");
    }
    println!("==========================================================");

    axum::serve(listener, app).await?;
    Ok(())
}

async fn serve_workbench() -> Html<&'static str> {
    Html(include_str!("workbench.html"))
}

static TASK_COUNTER: AtomicU64 = AtomicU64::new(1);

fn init_task_counter(restored: Option<&ResearchState>) {
    let mut max_num = 0u64;
    if let Some(st) = restored
        && let Some(n) = st.task_id.strip_prefix("exp-web-").and_then(|s| s.parse::<u64>().ok())
    {
        max_num = max_num.max(n);
    }
    if let Ok(entries) = fs::read_dir("output/tasks") {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && let Some(n) = name.strip_prefix("exp-web-").and_then(|s| s.parse::<u64>().ok())
            {
                max_num = max_num.max(n);
            }
        }
    }
    if max_num > 0 {
        TASK_COUNTER.store(max_num + 1, Ordering::Relaxed);
    }
}

async fn api_start(
    State(store): State<SharedStore>,
    Json(req): Json<StartReq>,
) -> (StatusCode, Json<serde_json::Value>) {
    let orchestrator = {
        let s = store.lock().await;
        Arc::clone(&s.orchestrator)
    };
    let diag = match orchestrator.ensure_sandbox_ready().await {
        Ok(d) => d,
        Err(err) => {
            let latest_diag = orchestrator.sandbox_status().await;
            let mut s = store.lock().await;
            s.sandbox_status = Some(latest_diag.clone());
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({
                    "ok": false,
                    "error": err.to_string(),
                    "sandbox_status": latest_diag,
                })),
            );
        }
    };

    let task_num = TASK_COUNTER.fetch_add(1, Ordering::Relaxed);
    let task_id = format!("exp-web-{task_num:03}");
    let local_pdfs = list_local_pdfs("papers");
    let generation = {
        let mut s = store.lock().await;
        s.run_generation += 1;
        s.sandbox_status = Some(diag);
        s.local_pdfs = local_pdfs.clone();
        s.state = Some(ResearchState::new(task_id, req.prompt, local_pdfs));
        s.paused_reason = None;
        s.latex_report = None;
        let _ = persist_session(&s.state, &s.paused_reason, &s.latex_report);
        s.run_generation
    };
    spawn_runner(store, orchestrator, generation);
    (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

async fn api_approve(State(store): State<SharedStore>) -> (StatusCode, Json<serde_json::Value>) {
    let orchestrator = {
        let s = store.lock().await;
        Arc::clone(&s.orchestrator)
    };
    let diag = match orchestrator.ensure_sandbox_ready().await {
        Ok(d) => d,
        Err(err) => {
            let latest_diag = orchestrator.sandbox_status().await;
            let mut s = store.lock().await;
            s.sandbox_status = Some(latest_diag.clone());
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({
                    "ok": false,
                    "error": err.to_string(),
                    "sandbox_status": latest_diag,
                })),
            );
        }
    };

    let generation = {
        let mut s = store.lock().await;
        if let Some(st) = s.state.as_mut() {
            Orchestrator::approve_all_waiting(st);
        }
        s.run_generation += 1;
        s.sandbox_status = Some(diag);
        s.paused_reason = None;
        let _ = persist_session(&s.state, &s.paused_reason, &s.latex_report);
        s.run_generation
    };
    spawn_runner(store, orchestrator, generation);
    (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

async fn api_prepare_sandbox(State(store): State<SharedStore>) -> (StatusCode, Json<serde_json::Value>) {
    let orchestrator = {
        let s = store.lock().await;
        Arc::clone(&s.orchestrator)
    };
    match orchestrator.ensure_sandbox_ready().await {
        Ok(diag) => {
            let mut s = store.lock().await;
            s.sandbox_status = Some(diag.clone());
            (
                StatusCode::OK,
                Json(serde_json::json!({ "ok": true, "sandbox_status": diag })),
            )
        }
        Err(err) => {
            let diag = orchestrator.sandbox_status().await;
            let mut s = store.lock().await;
            s.sandbox_status = Some(diag.clone());
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({
                    "ok": false,
                    "error": err.to_string(),
                    "sandbox_status": diag,
                })),
            )
        }
    }
}

async fn api_refresh_sandbox(State(store): State<SharedStore>) -> Json<serde_json::Value> {
    let orchestrator = {
        let s = store.lock().await;
        Arc::clone(&s.orchestrator)
    };
    let diag = orchestrator.sandbox_status().await;
    let pdfs = list_local_pdfs("papers");
    {
        let mut s = store.lock().await;
        s.sandbox_status = Some(diag.clone());
        s.local_pdfs = pdfs;
    }
    Json(serde_json::json!({ "ok": true, "sandbox_status": diag }))
}

async fn api_status(State(store): State<SharedStore>) -> Json<StatusResp> {
    let s = store.lock().await;
    let ledger_valid = s.state.as_ref().map(|st| st.verify_ledger_integrity()).unwrap_or(true);
    Json(StatusResp {
        state: s.state.clone(),
        paused_reason: s.paused_reason.clone(),
        latex_report: s.latex_report.clone(),
        ledger_valid,
        sandbox_status: s.sandbox_status.clone(),
        local_pdfs: s.local_pdfs.clone(),
    })
}

fn spawn_runner(store: SharedStore, orchestrator: Arc<Orchestrator>, generation: u64) {
    tokio::spawn(async move {
        loop {
            let mut st = {
                let s = store.lock().await;
                if s.run_generation != generation {
                    return;
                }
                let Some(st) = s.state.clone() else { return; };
                st
            };

            let outcome = orchestrator.step(&mut st).await;

            match outcome {
                Ok(StepOutcome::Continue) => {
                    let mut s = store.lock().await;
                    if s.run_generation != generation {
                        return;
                    }
                    s.state = Some(st);
                    let _ = persist_session(&s.state, &s.paused_reason, &s.latex_report);
                }
                Ok(StepOutcome::PausedForHuman { reason }) => {
                    let mut s = store.lock().await;
                    if s.run_generation != generation {
                        return;
                    }
                    s.state = Some(st);
                    s.paused_reason = Some(reason);
                    let _ = persist_session(&s.state, &s.paused_reason, &s.latex_report);
                    break;
                }
                Ok(StepOutcome::Completed) => {
                    let report_res = orchestrator.synthesize_latex_report(&mut st).await;
                    let diag = orchestrator.sandbox_status().await;
                    let mut s = store.lock().await;
                    if s.run_generation != generation {
                        return;
                    }
                    s.sandbox_status = Some(diag);
                    let mut report_err = None;
                    match report_res {
                        Ok(tex) => {
                            if let Err(e) = export_artifacts(&st, &tex) {
                                report_err = Some(format!("导出研究产物失败: {e}"));
                            }
                            s.latex_report = Some(tex);
                        }
                        Err(e) => {
                            report_err = Some(format!("LaTeX 报告生成失败: {e}"));
                        }
                    }
                    s.state = Some(st);
                    s.paused_reason = report_err;
                    let _ = persist_session(&s.state, &s.paused_reason, &s.latex_report);
                    break;
                }
                Err(e) => {
                    let mut s = store.lock().await;
                    if s.run_generation != generation {
                        return;
                    }
                    s.state = Some(st);
                    s.paused_reason = Some(format!("编排执行出错: {e}"));
                    let _ = persist_session(&s.state, &s.paused_reason, &s.latex_report);
                    break;
                }
            }
        }
    });
}

fn persist_session(
    state: &Option<ResearchState>,
    paused_reason: &Option<String>,
    latex_report: &Option<String>,
) -> Result<()> {
    fs::create_dir_all("output")?;
    let snapshot = PersistedSession {
        state: state.clone(),
        paused_reason: paused_reason.clone(),
        latex_report: latex_report.clone(),
    };
    let json = serde_json::to_string_pretty(&snapshot)?;
    fs::write("output/latest_state.json", &json)?;
    if let Some(st) = state {
        let task_dir = Path::new("output/tasks").join(&st.task_id);
        fs::create_dir_all(&task_dir)?;
        fs::write(task_dir.join("session.json"), &json)?;
    }
    Ok(())
}

fn load_persisted_session() -> Option<PersistedSession> {
    let raw = fs::read_to_string("output/latest_state.json").ok()?;
    serde_json::from_str(&raw).ok()
}

fn export_artifacts(state: &ResearchState, latex_source: &str) -> Result<()> {
    fs::create_dir_all("output")?;
    let mut all_bibtex = String::new();
    for card in &state.paper_cards {
        if let Some(bib) = card["bibtex"].as_str() {
            all_bibtex.push_str(bib);
            all_bibtex.push_str("\n\n");
        }
    }
    let ledger_json = serde_json::to_string_pretty(state)?;
    fs::write("output/references.bib", &all_bibtex)?;
    fs::write("output/report.tex", latex_source)?;
    fs::write("output/trace_ledger.json", &ledger_json)?;

    let task_dir = Path::new("output/tasks").join(&state.task_id);
    fs::create_dir_all(&task_dir)?;
    fs::write(task_dir.join("references.bib"), &all_bibtex)?;
    fs::write(task_dir.join("report.tex"), latex_source)?;
    fs::write(task_dir.join("trace_ledger.json"), &ledger_json)?;
    Ok(())
}
