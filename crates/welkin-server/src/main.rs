use anyhow::Result;
use axum::{
    extract::State,
    response::Html,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::{fs, sync::Arc};
use tokio::sync::Mutex;
use tower_http::services::ServeDir;
use welkin_core::ResearchState;
use welkin_orchestrator::{Orchestrator, StepOutcome};

struct AppStore {
    orchestrator: Orchestrator,
    state: Option<ResearchState>,
    paused_reason: Option<String>,
    latex_report: Option<String>,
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
}

#[tokio::main]
async fn main() -> Result<()> {
    fs::create_dir_all("output")?;
    let store: SharedStore = Arc::new(Mutex::new(AppStore {
        orchestrator: Orchestrator::new("http://localhost:11434", "qwen2.5:3b"),
        state: None,
        paused_reason: None,
        latex_report: None,
    }));

    let app = Router::new()
        .route("/", get(serve_workbench))
        .route("/api/start", post(api_start))
        .route("/api/approve", post(api_approve))
        .route("/api/status", get(api_status))
        .nest_service("/output", ServeDir::new("output"))
        .with_state(store);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
    println!("==========================================================");
    println!("  Welkin-Mind Workbench 已启动！");
    println!("  请在浏览器打开: http://localhost:3000");
    println!("==========================================================");

    axum::serve(listener, app).await?;
    Ok(())
}

async fn serve_workbench() -> Html<&'static str> {
    Html(include_str!("workbench.html"))
}

async fn api_start(State(store): State<SharedStore>, Json(req): Json<StartReq>) -> Json<serde_json::Value> {
    {
        let mut s = store.lock().await;
        s.state = Some(ResearchState::new("exp-web-001", req.prompt, vec![]));
        s.paused_reason = None;
        s.latex_report = None;
    }
    spawn_runner(store);
    Json(serde_json::json!({ "ok": true }))
}

async fn api_approve(State(store): State<SharedStore>) -> Json<serde_json::Value> {
    {
        let mut s = store.lock().await;
        if let Some(st) = s.state.as_mut() {
            Orchestrator::approve_all_waiting(st);
        }
        s.paused_reason = None;
    }
    spawn_runner(store);
    Json(serde_json::json!({ "ok": true }))
}

async fn api_status(State(store): State<SharedStore>) -> Json<StatusResp> {
    let s = store.lock().await;
    let ledger_valid = s.state.as_ref().map(|st| st.verify_ledger_integrity()).unwrap_or(true);
    Json(StatusResp {
        state: s.state.clone(),
        paused_reason: s.paused_reason.clone(),
        latex_report: s.latex_report.clone(),
        ledger_valid,
    })
}

fn spawn_runner(store: SharedStore) {
    tokio::spawn(async move {
        loop {
            let outcome = {
                let mut s = store.lock().await;
                let Some(mut st) = s.state.take() else { return; };
                let res = s.orchestrator.step(&mut st).await;
                s.state = Some(st);
                res
            };

            match outcome {
                Ok(StepOutcome::Continue) => continue,
                Ok(StepOutcome::PausedForHuman { reason }) => {
                    let mut s = store.lock().await;
                    s.paused_reason = Some(reason);
                    break;
                }
                Ok(StepOutcome::Completed) => {
                    let mut s = store.lock().await;
                    if let Some(mut st) = s.state.take() {
                        if let Ok(tex) = s.orchestrator.synthesize_latex_report(&mut st).await {
                            let _ = export_artifacts(&st, &tex);
                            s.latex_report = Some(tex);
                        }
                        s.state = Some(st);
                    }
                    s.paused_reason = None;
                    break;
                }
                Err(e) => {
                    let mut s = store.lock().await;
                    s.paused_reason = Some(format!("编排执行出错: {e}"));
                    break;
                }
            }
        }
    });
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
    fs::write("output/references.bib", &all_bibtex)?;
    fs::write("output/report.tex", latex_source)?;
    fs::write("output/trace_ledger.json", serde_json::to_string_pretty(state)?)?;
    Ok(())
}
