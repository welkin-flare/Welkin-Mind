use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::Command;

const DEFAULT_SANDBOX_IMAGE: &str = "welkin-sandbox:py311";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxMode {
    Auto,
    Docker,
    Subprocess,
}

impl SandboxMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "docker" | "container" => Self::Docker,
            "subprocess" | "local" => Self::Subprocess,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SandboxConfig {
    pub work_dir: String,
    pub docker_bin: String,
    pub docker_image: String,
    pub mode: SandboxMode,
}

impl SandboxConfig {
    pub fn new(work_dir: impl Into<String>) -> Self {
        let docker_bin = std::env::var("WELKIN_DOCKER_BIN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(detect_docker_bin);
        let docker_image = std::env::var("WELKIN_SANDBOX_IMAGE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_SANDBOX_IMAGE.to_string());
        let mode = std::env::var("WELKIN_SANDBOX_MODE")
            .map(|s| SandboxMode::parse(&s))
            .unwrap_or(SandboxMode::Auto);
        Self {
            work_dir: work_dir.into(),
            docker_bin,
            docker_image,
            mode,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DockerStatus {
    Ready,
    NotInstalled,
    DaemonUnavailable(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxResult {
    pub mode: String, // "docker_container" 或 "isolated_subprocess"
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub generated_files: Vec<String>,
}

pub struct WelkinSandbox {
    config: SandboxConfig,
}

impl Default for WelkinSandbox {
    fn default() -> Self {
        Self::new("output/sandbox")
    }
}

impl WelkinSandbox {
    pub fn new(work_dir: impl Into<String>) -> Self {
        Self {
            config: SandboxConfig::new(work_dir),
        }
    }

    pub fn with_config(config: SandboxConfig) -> Self {
        Self { config }
    }

    /// 执行 Python 实验脚本并收集产出的 JSON 指标与图表文件
    pub fn run_python_experiment(&self, task_id: &str, python_code: &str) -> Result<SandboxResult> {
        let dir_path = Path::new(&self.config.work_dir).join(task_id);
        fs::create_dir_all(&dir_path).context("创建沙盒工作目录失败")?;

        // 清理上一次残留的产物文件，避免失败运行误读旧产物
        if let Ok(entries) = fs::read_dir(&dir_path) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                    if matches!(ext, "json" | "png" | "csv") {
                        let _ = fs::remove_file(p);
                    }
                }
            }
        }

        let script_path = dir_path.join("experiment.py");
        fs::write(&script_path, python_code).context("写入实验脚本失败")?;

        let abs_dir = fs::canonicalize(&dir_path).unwrap_or_else(|_| dir_path.clone());
        let abs_str = normalize_host_mount_path(&abs_dir);

        let (mode, output) = match self.config.mode {
            SandboxMode::Subprocess => self.run_in_subprocess(&dir_path)?,
            SandboxMode::Docker => match probe_docker(&self.config.docker_bin) {
                DockerStatus::Ready => self.run_in_docker(&abs_str)?,
                DockerStatus::NotInstalled => {
                    bail!("WELKIN_SANDBOX_MODE=docker，但未检测到 Docker CLI ({})", self.config.docker_bin);
                }
                DockerStatus::DaemonUnavailable(reason) => {
                    bail!("WELKIN_SANDBOX_MODE=docker，但 Docker 守护进程不可用: {reason}");
                }
            },
            SandboxMode::Auto => match probe_docker(&self.config.docker_bin) {
                DockerStatus::Ready => self.run_in_docker(&abs_str)?,
                DockerStatus::NotInstalled => {
                    println!("    [WelkinSandbox] 未检测到 Docker CLI，切换至本地目录隔离进程模式执行实验...");
                    self.run_in_subprocess(&dir_path)?
                }
                DockerStatus::DaemonUnavailable(reason) => {
                    println!("    [WelkinSandbox] Docker 守护进程未就绪 ({reason})，切换至本地目录隔离进程模式执行实验...");
                    self.run_in_subprocess(&dir_path)?
                }
            },
        };

        // 扫描沙盒产出的真实指标 JSON 与图表 PNG
        let mut generated_files = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir_path) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                    if matches!(ext, "json" | "png" | "csv") {
                        generated_files.push(p.to_string_lossy().replace('\\', "/"));
                    }
                }
            }
        }
        generated_files.sort();

        Ok(SandboxResult {
            mode,
            exit_code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            generated_files,
        })
    }

    fn run_in_docker(&self, abs_host_dir: &str) -> Result<(String, std::process::Output)> {
        ensure_sandbox_image(&self.config.docker_bin, &self.config.docker_image)?;
        println!(
            "    [WelkinSandbox] 检测到 Docker 引擎，正在启动无网络隔离容器执行实验 (镜像: {})...",
            self.config.docker_image
        );
        let args = build_docker_run_args(abs_host_dir, &self.config.docker_image);
        let out = Command::new(&self.config.docker_bin)
            .args(&args)
            .output()
            .with_context(|| format!("启动 Docker 容器失败 (命令: {})", self.config.docker_bin))?;
        Ok(("docker_container".to_string(), out))
    }

    fn run_in_subprocess(&self, dir_path: &Path) -> Result<(String, std::process::Output)> {
        let py_bin = std::env::var("WELKIN_PYTHON")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "python".to_string());
        let out = Command::new(&py_bin)
            .arg("experiment.py")
            .current_dir(dir_path)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .output()
            .context("启动沙盒 Python 进程失败")?;
        Ok(("isolated_subprocess".to_string(), out))
    }
}

fn detect_docker_bin() -> String {
    #[cfg(windows)]
    {
        let standard_win = r"C:\Program Files\Docker\Docker\resources\bin\docker.exe";
        if Path::new(standard_win).exists() {
            return standard_win.to_string();
        }
    }
    "docker".to_string()
}

fn normalize_host_mount_path(path: &Path) -> String {
    path.to_string_lossy().trim_start_matches(r"\\?\").to_string()
}

fn probe_docker(docker_bin: &str) -> DockerStatus {
    match Command::new(docker_bin).arg("info").output() {
        Ok(out) if out.status.success() => DockerStatus::Ready,
        Ok(out) => {
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let summary = msg.lines().next().unwrap_or("docker info failed").to_string();
            DockerStatus::DaemonUnavailable(summary)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => DockerStatus::NotInstalled,
        Err(err) => DockerStatus::DaemonUnavailable(err.to_string()),
    }
}

fn ensure_sandbox_image(docker_bin: &str, image: &str) -> Result<()> {
    let inspected = Command::new(docker_bin)
        .args(["image", "inspect", image])
        .output()
        .with_context(|| format!("检查 Docker 镜像 {image} 失败"))?;
    if inspected.status.success() {
        return Ok(());
    }

    let dockerfile = if Path::new("docker/Dockerfile.sandbox").exists() {
        Path::new("docker/Dockerfile.sandbox").to_path_buf()
    } else {
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docker/Dockerfile.sandbox")).to_path_buf()
    };

    if image == DEFAULT_SANDBOX_IMAGE && dockerfile.exists() {
        let context_dir = dockerfile.parent().unwrap_or_else(|| Path::new("."));
        println!("    [WelkinSandbox] 本地未发现镜像 {image}，正在基于 {} 构建...", dockerfile.display());
        let build = Command::new(docker_bin)
            .args(["build", "-t", image, "-f"])
            .arg(&dockerfile)
            .arg(context_dir)
            .output()
            .context("执行 docker build 失败")?;
        if !build.status.success() {
            bail!(
                "构建 Docker 沙盒镜像 {image} 失败: {}",
                String::from_utf8_lossy(&build.stderr).trim()
            );
        }
    }
    Ok(())
}

pub fn build_docker_run_args(abs_host_dir: &str, image: &str) -> Vec<String> {
    vec![
        "run".to_string(),
        "--rm".to_string(),
        "--network".to_string(),
        "none".to_string(),
        "--memory".to_string(),
        "512m".to_string(),
        "--cpus".to_string(),
        "1.0".to_string(),
        "--pids-limit".to_string(),
        "64".to_string(),
        "--cap-drop".to_string(),
        "ALL".to_string(),
        "--security-opt".to_string(),
        "no-new-privileges".to_string(),
        "-e".to_string(),
        "PYTHONUTF8=1".to_string(),
        "-e".to_string(),
        "PYTHONIOENCODING=utf-8".to_string(),
        "-e".to_string(),
        "MPLCONFIGDIR=/tmp/matplotlib".to_string(),
        "-v".to_string(),
        format!("{abs_host_dir}:/workspace"),
        "-w".to_string(),
        "/workspace".to_string(),
        image.to_string(),
        "python".to_string(),
        "experiment.py".to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sandbox_mode_parse() {
        assert_eq!(SandboxMode::parse("docker"), SandboxMode::Docker);
        assert_eq!(SandboxMode::parse("SUBPROCESS"), SandboxMode::Subprocess);
        assert_eq!(SandboxMode::parse("auto"), SandboxMode::Auto);
        assert_eq!(SandboxMode::parse("other"), SandboxMode::Auto);
    }

    #[test]
    fn test_build_docker_run_args() {
        let args = build_docker_run_args("/tmp/exp", "welkin-sandbox:py311");
        assert!(args.windows(2).any(|w| w == ["--network", "none"]));
        assert!(args.windows(2).any(|w| w == ["--memory", "512m"]));
        assert!(args.windows(2).any(|w| w == ["--cap-drop", "ALL"]));
        assert!(args.windows(2).any(|w| w == ["-v", "/tmp/exp:/workspace"]));
        assert_eq!(args.last().map(String::as_str), Some("experiment.py"));
    }

    #[test]
    fn test_strict_docker_mode_errors_when_unavailable() {
        let temp_dir = std::env::temp_dir().join("welkin_sandbox_strict_docker_test");
        let _ = fs::remove_dir_all(&temp_dir);
        let sandbox = WelkinSandbox::with_config(SandboxConfig {
            work_dir: temp_dir.to_string_lossy().to_string(),
            docker_bin: "__nonexistent_docker_bin__".to_string(),
            docker_image: DEFAULT_SANDBOX_IMAGE.to_string(),
            mode: SandboxMode::Docker,
        });
        let err = sandbox
            .run_python_experiment("step-docker", "print('hi')")
            .expect_err("strict docker mode should fail when docker is missing");
        assert!(err.to_string().contains("WELKIN_SANDBOX_MODE=docker"));
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_sandbox_executes_python_script() {
        let temp_dir = std::env::temp_dir().join("welkin_sandbox_unit_test");
        let _ = fs::remove_dir_all(&temp_dir);
        let sandbox = WelkinSandbox::with_config(SandboxConfig {
            work_dir: temp_dir.to_string_lossy().to_string(),
            docker_bin: "docker".to_string(),
            docker_image: DEFAULT_SANDBOX_IMAGE.to_string(),
            mode: SandboxMode::Subprocess,
        });
        let res = sandbox
            .run_python_experiment("unit-1", "import json\nwith open('metrics.json', 'w') as f:\n    json.dump({'ok': True}, f)\nprint('done')")
            .expect("sandbox run should succeed");
        assert_eq!(res.exit_code, 0);
        assert!(res.stdout.contains("done"));
        assert!(res.generated_files.iter().any(|p| p.ends_with("metrics.json")));
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_sandbox_cleans_stale_artifacts_before_run() {
        let temp_dir = std::env::temp_dir().join("welkin_sandbox_stale_test");
        let _ = fs::remove_dir_all(&temp_dir);
        let step_dir = temp_dir.join("step-stale");
        fs::create_dir_all(&step_dir).unwrap();
        fs::write(step_dir.join("metrics.json"), "{}").unwrap();

        let sandbox = WelkinSandbox::with_config(SandboxConfig {
            work_dir: temp_dir.to_string_lossy().to_string(),
            docker_bin: "docker".to_string(),
            docker_image: DEFAULT_SANDBOX_IMAGE.to_string(),
            mode: SandboxMode::Subprocess,
        });
        let res = sandbox
            .run_python_experiment("step-stale", "import sys\nsys.exit(1)")
            .expect("sandbox run should return result");
        assert_eq!(res.exit_code, 1);
        assert!(res.generated_files.is_empty());
        let _ = fs::remove_dir_all(&temp_dir);
    }
}
