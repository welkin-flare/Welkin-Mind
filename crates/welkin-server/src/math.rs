use super::{SharedStore, State};
use axum::{Json, http::StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use tokio::sync::Semaphore;
use welkin_orchestrator::math::{proof_source, validate_goal};

static CHECKS: Semaphore = Semaphore::const_new(2);

type HttpError = (StatusCode, Json<Value>);
fn error(code: StatusCode, message: impl ToString) -> HttpError {
    (code, Json(json!({ "error": message.to_string() })))
}

#[derive(Deserialize, Serialize)]
pub(super) struct Skill {
    id: String,
    title: String,
    version: String,
    enabled: bool,
    instructions: String,
    goal: String,
    proof: String,
}
#[derive(Deserialize)]
struct Catalog {
    schema_version: u8,
    skills: Vec<Skill>,
}

async fn catalog() -> anyhow::Result<Vec<Skill>> {
    let root = std::env::var_os("WELKIN_SKILLS_DIR").unwrap_or_else(|| "skills".into());
    let path = std::path::PathBuf::from(root).join("catalog.json");
    let raw = tokio::fs::read(&path)
        .await
        .map_err(|e| anyhow::anyhow!("读取 {} 失败：{e}", path.display()))?;
    let catalog: Catalog = serde_json::from_slice(&raw)?;
    anyhow::ensure!(catalog.schema_version == 1, "不支持的 skill 仓库格式");
    let mut ids = HashSet::new();
    for skill in &catalog.skills {
        anyhow::ensure!(
            !skill.id.is_empty() && ids.insert(&skill.id),
            "skill ID 为空或重复"
        );
        if skill.enabled {
            proof_source(&skill.goal, &skill.proof)
                .map_err(|e| anyhow::anyhow!("skill {}：{e}", skill.id))?;
        }
    }
    Ok(catalog.skills.into_iter().filter(|s| s.enabled).collect())
}

pub(super) async fn skills() -> Result<Json<Vec<Skill>>, HttpError> {
    catalog()
        .await
        .map(Json)
        .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))
}

#[derive(Deserialize)]
pub(super) struct Verify {
    goal: String,
    proof: String,
}

pub(super) async fn verify(
    State(store): State<SharedStore>,
    Json(req): Json<Verify>,
) -> Result<Json<Value>, HttpError> {
    let source = proof_source(&req.goal, &req.proof)
        .map_err(|e| error(StatusCode::UNPROCESSABLE_ENTITY, e))?;
    let permit = CHECKS.try_acquire().map_err(|_| {
        error(
            StatusCode::TOO_MANY_REQUESTS,
            "两个证明正在运行，请稍后重试",
        )
    })?;
    let orchestrator = store.lock().await.orchestrator.clone();
    // Retain the deadline and container cleanup even if the browser disconnects.
    let result = tokio::spawn(async move {
        let _permit = permit;
        orchestrator.verify_lean(&source).await
    })
    .await
    .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?
    .map_err(|e| error(StatusCode::SERVICE_UNAVAILABLE, e))?;
    Ok(Json(
        json!({"verified": result.accepted, "diagnostics": result.diagnostics}),
    ))
}

#[derive(Deserialize)]
pub(super) struct Suggest {
    goal: String,
    skill_id: Option<String>,
}

pub(super) async fn suggest(
    State(store): State<SharedStore>,
    Json(req): Json<Suggest>,
) -> Result<Json<Value>, HttpError> {
    validate_goal(&req.goal).map_err(|e| error(StatusCode::UNPROCESSABLE_ENTITY, e))?;
    let guide = if let Some(id) = req.skill_id {
        catalog()
            .await
            .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| {
                error(
                    StatusCode::BAD_REQUEST,
                    "所选 skill 已停用或移除，请刷新技能库",
                )
            })?
            .instructions
    } else {
        String::new()
    };
    let orchestrator = store.lock().await.orchestrator.clone();
    let proof = orchestrator
        .suggest_lean(&req.goal, &guide)
        .await
        .map_err(|e| error(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(json!({"proof": proof})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use welkin_orchestrator::WelkinSandbox;

    #[tokio::test]
    #[ignore = "requires the Docker image built by scripts/setup-lean.py"]
    async fn stock_proofs_match_the_lean_kernel() {
        let catalog: Catalog =
            serde_json::from_str(include_str!("../../../skills/catalog.json")).unwrap();
        let sandbox = WelkinSandbox::default();
        for skill in catalog.skills {
            let source = proof_source(&skill.goal, &skill.proof).unwrap();
            let result = sandbox.check_lean(&source).await.unwrap();
            assert!(result.accepted, "{}: {}", skill.id, result.diagnostics);
        }
        let false_goal = proof_source("(1 : Nat) + 1 = 3", "rfl").unwrap();
        let rejected = sandbox.check_lean(&false_goal).await.unwrap();
        assert!(!rejected.accepted && !rejected.diagnostics.is_empty());
    }
}
