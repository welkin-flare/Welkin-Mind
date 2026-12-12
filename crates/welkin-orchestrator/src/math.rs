use super::Orchestrator;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use welkin_sandbox::lean::LeanCheck;

pub const TACTICS: &str = "rfl, decide, omega, grind, simp, simp_all, assumption, trivial, constructor, left, right, intro h …, exact h。分支可用 · 开头。";

/// Keep both model suggestions and manual input in a deliberately small Lean fragment.
/// Commands, elaborator hooks and placeholders are outside this grammar.
pub fn validate_goal(goal: &str) -> Result<()> {
    ensure!(
        !goal.trim().is_empty() && goal.len() <= 2048,
        "请输入 1–2048 字节的 Lean 命题"
    );
    ensure!(
        !goal.contains("--")
            && goal
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " ():+-*<>=,∀∃→↔¬∧∨≤≥≠".contains(c)),
        "命题须写在一行，可使用量词、逻辑连接词、整数和自然数运算"
    );
    for word in goal
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        ensure!(
            word.bytes().all(|c| c.is_ascii_digit())
                || variable(word)
                || matches!(word, "Prop" | "True" | "False" | "Nat" | "Int"),
            "命题中不支持 {word}，变量请用单个英文字母"
        );
    }
    Ok(())
}

fn variable(word: &str) -> bool {
    word.len() == 1 && word.as_bytes()[0].is_ascii_alphabetic()
}

pub fn proof_source(goal: &str, proof: &str) -> Result<String> {
    validate_goal(goal)?;
    ensure!(
        !proof.trim().is_empty() && proof.len() <= 4096,
        "请输入 1–4096 字节的证明步骤"
    );
    let mut source = format!(
        "import Std\nset_option autoImplicit false\n\ntheorem welkin_goal : (({}) : Prop) := by\n",
        goal.trim()
    );
    for (i, line) in proof.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let body = line.trim().strip_prefix('·').unwrap_or(line.trim()).trim();
        let words: Vec<_> = body.split_ascii_whitespace().collect();
        let valid = match words.as_slice() {
            [
                "rfl" | "decide" | "omega" | "grind" | "simp" | "simp_all" | "assumption"
                | "trivial" | "constructor" | "left" | "right",
            ] => true,
            ["intro", names @ ..] => names.iter().all(|n| variable(n)),
            ["exact", name] => variable(name),
            _ => false,
        };
        ensure!(
            valid
                && line
                    .chars()
                    .all(|c| c == ' ' || c == '·' || c.is_ascii_alphabetic()),
            "证明第 {} 行不支持。可用策略有 {TACTICS}",
            i + 1
        );
        source.push_str("  ");
        source.push_str(line.trim_end());
        source.push('\n');
    }
    Ok(source)
}

impl Orchestrator {
    pub async fn suggest_lean(&self, goal: &str, instructions: &str) -> Result<String> {
        validate_goal(goal)?;
        let prompt = format!(
            "Write a Lean 4 tactic proof of exactly the supplied proposition, using import Std. Return JSON with a single string field proof containing only tactic lines, without by or fences. Supported tactics: {TACTICS}"
        );
        let user = format!("Skill guidance:\n{instructions}\nProposition:\n{goal}");
        let (raw, _) = self.llm.chat_json(&prompt, &user).await?;
        #[derive(Deserialize)]
        struct Draft {
            proof: String,
        }
        Ok(serde_json::from_str::<Draft>(&raw)
            .context("模型没有返回 proof 字段，请手动填写证明")?
            .proof)
    }

    pub async fn verify_lean(&self, source: &str) -> Result<LeanCheck> {
        self.sandbox.check_lean(source).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builds_one_proposition_and_rejects_unfinished_proofs() {
        assert!(proof_source("∀ P : Prop, P → P", "intro P h\nexact h").is_ok());
        assert!(proof_source("1 + 1 = 2", "rfl").is_ok());
        for proof in [
            "sorry",
            "admit",
            "exact sorry",
            "rfl\n#check True",
            "native_decide",
        ] {
            assert!(proof_source("False", proof).is_err());
        }
        for goal in [
            "",
            "True\nexample",
            "by sorry",
            "True) := by trivial --",
            "/-",
        ] {
            assert!(proof_source(goal, "rfl").is_err());
        }
    }
}
