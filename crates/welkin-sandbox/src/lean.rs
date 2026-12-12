use super::{CONTAINER_SEQ, WelkinSandbox};
use anyhow::{Context, Result, bail, ensure};
use std::{process::Stdio, sync::atomic::Ordering, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

const IMAGE: &str = "welkin-lean:4.24.0";

pub struct LeanCheck {
    pub accepted: bool,
    pub diagnostics: String,
}

impl WelkinSandbox {
    /// The server supplies a bounded, validated theorem. No host directory is mounted.
    pub async fn check_lean(&self, source: &str) -> Result<LeanCheck> {
        ensure!(
            !self.config.disallow_local,
            "请将 WELKIN_SANDBOX_MODE 设置为 docker"
        );
        let name = format!(
            "welkin-lean-{}-{}",
            std::process::id(),
            CONTAINER_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let mut child = Command::new(&self.config.docker_bin)
            .args([
                "run",
                "--rm",
                "-i",
                "--pull=never",
                "--name",
                &name,
                "--network",
                "none",
                "--read-only",
                "--user",
                "65534:65534",
                "--memory",
                "768m",
                "--cpus",
                "1",
                "--pids-limit",
                "64",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--log-driver",
                "none",
                "--entrypoint",
                "/opt/lean/bin/lean",
                IMAGE,
                "-j1",
                "-DwarningAsError=true",
                "--stdin",
            ])
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("启动 Docker 失败，请检查 Docker Desktop 或 Docker Engine")?;
        let mut stdin = child.stdin.take().context("无法向 Lean 传入命题")?;
        let run = async {
            let send = async {
                let result = stdin.write_all(source.as_bytes()).await;
                drop(stdin);
                result
            };
            let (written, output) = tokio::join!(send, child.wait_with_output());
            let output = output.context("等待 Docker 返回失败")?;
            let code = output.status.code();
            let logs = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            if !matches!(code, Some(0 | 1)) || (code == Some(1) && !logs.contains("error:")) {
                bail!("Lean 容器未完成检查，请检查镜像和资源。{}", logs.trim());
            }
            written.context("向 Lean 传入命题失败")?;
            Ok(LeanCheck {
                accepted: output.status.success(),
                diagnostics: logs.trim().chars().take(12000).collect(),
            })
        };
        let seconds = self.config.timeout_secs.clamp(1, 60);
        match timeout(Duration::from_secs(seconds), run).await {
            Ok(result) => result,
            Err(_) => {
                let _ = timeout(
                    Duration::from_secs(5),
                    Command::new(&self.config.docker_bin)
                        .args(["rm", "-f", &name])
                        .kill_on_drop(true)
                        .output(),
                )
                .await;
                bail!("Lean 检查超过 {seconds} 秒，请简化证明后重试")
            }
        }
    }
}
