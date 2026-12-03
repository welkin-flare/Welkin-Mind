use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxResult {
    pub mode: String, // "docker_container" 或 "isolated_subprocess"
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub generated_files: Vec<String>,
}

pub struct WelkinSandbox {
    work_dir: String,
}

impl Default for WelkinSandbox {
    fn default() -> Self {
        Self::new("output/sandbox")
    }
}

impl WelkinSandbox {
    pub fn new(work_dir: impl Into<String>) -> Self {
        Self { work_dir: work_dir.into() }
    }

    /// 执行 Python 实验脚本并收集产出的 JSON 指标与图表文件
    pub fn run_python_experiment(&self, task_id: &str, python_code: &str) -> Result<SandboxResult> {
        let dir_path = Path::new(&self.work_dir).join(task_id);
        fs::create_dir_all(&dir_path).context("创建沙盒工作目录失败")?;

        let script_path = dir_path.join("experiment.py");
        fs::write(&script_path, python_code).context("写入实验脚本失败")?;

        let abs_dir = fs::canonicalize(&dir_path).unwrap_or_else(|_| dir_path.clone());
        let abs_str = abs_dir.to_string_lossy().trim_start_matches(r"\\?\").to_string();

        // 1. 检测本地 Docker 是否正在运行
        let docker_available = Command::new("docker")
            .arg("info")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);

        let (mode, output) = if docker_available {
            println!("    [WelkinSandbox] 检测到 Docker 引擎，正在启动无网络隔离容器执行实验...");
            let out = Command::new("docker")
                .args([
                    "run", "--rm",
                    "--network", "none",
                    "--memory", "512m",
                    "-v", &format!("{}:/workspace", abs_str),
                    "-w", "/workspace",
                    "python:3.11-slim",
                    "python", "experiment.py",
                ])
                .output()
                .context("启动 Docker 容器失败")?;
            ("docker_container".to_string(), out)
        } else {
            println!("    [WelkinSandbox] Docker 未运行，切换至本地目录隔离进程模式执行实验...");
            let out = Command::new("python")
                .arg("experiment.py")
                .current_dir(&dir_path)
                .output()
                .context("启动沙盒 Python 进程失败")?;
            ("isolated_subprocess".to_string(), out)
        };

        // 2. 扫描沙盒产出的真实指标 JSON 与图表 PNG
        let mut generated_files = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir_path) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                    if matches!(ext, "json" | "png" | "csv") {
                        generated_files.push(p.to_string_lossy().to_string());
                    }
                }
            }
        }

        Ok(SandboxResult {
            mode,
            exit_code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            generated_files,
        })
    }
}
