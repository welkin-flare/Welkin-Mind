pub mod lean;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::process::Command;

const DEFAULT_SANDBOX_IMAGE: &str = "welkin-sandbox:py311-v2";
const DEFAULT_TIMEOUT_SECS: u64 = 120;
static CONTAINER_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxMode {
    DockerOnly,
}

impl SandboxMode {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "docker" | "container" | "auto" => Ok(Self::DockerOnly),
            "subprocess" | "local" => {
                bail!("安全策略禁止在宿主机本地执行实验（WELKIN_SANDBOX_MODE={raw}），必须启动 Docker 沙盒环境")
            }
            other => bail!("不支持的沙盒模式: {other}（仅支持 Docker 沙盒模式）"),
        }
    }

    pub fn as_str(self) -> &'static str {
        "docker_only"
    }
}

#[derive(Debug, Clone)]
pub struct SandboxConfig {
    pub work_dir: String,
    pub docker_bin: String,
    pub docker_image: String,
    pub timeout_secs: u64,
    pub pip_index_url: Option<String>,
    pub disallow_local: bool,
}

impl SandboxConfig {
    pub fn new(work_dir: impl Into<String>) -> Self {
        let docker_bin = read_non_empty_env("WELKIN_DOCKER_BIN").unwrap_or_else(detect_docker_bin);
        let docker_image = read_non_empty_env("WELKIN_SANDBOX_IMAGE")
            .unwrap_or_else(|| DEFAULT_SANDBOX_IMAGE.to_string());
        let timeout_secs = std::env::var("WELKIN_SANDBOX_TIMEOUT_SECS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_TIMEOUT_SECS);
        let pip_index_url = read_non_empty_env("WELKIN_PIP_INDEX_URL");
        let disallow_local = std::env::var("WELKIN_SANDBOX_MODE")
            .map(|s| SandboxMode::parse(&s).is_err())
            .unwrap_or(false);

        Self {
            work_dir: work_dir.into(),
            docker_bin,
            docker_image,
            timeout_secs,
            pip_index_url,
            disallow_local,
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
pub struct SandboxDiagnostics {
    pub mode: String,
    pub ready: bool,
    pub docker_available: bool,
    pub docker_detail: String,
    pub docker_image: String,
    pub docker_image_ready: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxResult {
    pub mode: String, // 严格限定为 "docker_container"
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub generated_files: Vec<String>,
    #[serde(default)]
    pub timed_out: bool,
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

    /// 探测 Docker 沙盒环境状态（严禁在宿主机本地直接运行实验）
    pub async fn probe_status(&self) -> SandboxDiagnostics {
        if self.config.disallow_local {
            return SandboxDiagnostics {
                mode: "docker_only".to_string(),
                ready: false,
                docker_available: false,
                docker_detail: "检测到非法的本地执行模式配置".to_string(),
                docker_image: self.config.docker_image.clone(),
                docker_image_ready: false,
                message: "安全策略禁止宿主机本地执行（请移除 WELKIN_SANDBOX_MODE=subprocess/local 并启动 Docker）".to_string(),
            };
        }

        match probe_docker(&self.config.docker_bin).await {
            DockerStatus::Ready => {
                let image_ready =
                    inspect_docker_image(&self.config.docker_bin, &self.config.docker_image).await;
                let message = if image_ready {
                    format!("Docker 沙盒已就绪（镜像 {}）", self.config.docker_image)
                } else {
                    format!(
                        "Docker 守护进程已启动，但沙盒镜像 {} 尚未构建，请点击“构建沙盒镜像”按钮完成初始化",
                        self.config.docker_image
                    )
                };
                SandboxDiagnostics {
                    mode: "docker_only".to_string(),
                    ready: image_ready,
                    docker_available: true,
                    docker_detail: "Docker 守护进程运行中".to_string(),
                    docker_image: self.config.docker_image.clone(),
                    docker_image_ready: image_ready,
                    message,
                }
            }
            DockerStatus::NotInstalled => SandboxDiagnostics {
                mode: "docker_only".to_string(),
                ready: false,
                docker_available: false,
                docker_detail: format!("未检测到 Docker CLI ({})", self.config.docker_bin),
                docker_image: self.config.docker_image.clone(),
                docker_image_ready: false,
                message: "未检测到 Docker CLI：必须安装并启动 Docker 沙盒环境才可使用，禁止本地运行".to_string(),
            },
            DockerStatus::DaemonUnavailable(reason) => SandboxDiagnostics {
                mode: "docker_only".to_string(),
                ready: false,
                docker_available: false,
                docker_detail: reason.clone(),
                docker_image: self.config.docker_image.clone(),
                docker_image_ready: false,
                message: format!(
                    "Docker 守护进程未启动 ({reason})：请先启动 Docker Desktop / Docker Engine 后再使用"
                ),
            },
        }
    }

    /// 前置门禁检查并自动构建缺失的默认沙盒镜像；若 Docker 未启动则报错阻断
    pub async fn ensure_ready(&self) -> Result<SandboxDiagnostics> {
        if self.config.disallow_local {
            bail!("安全策略禁止宿主机本地执行（WELKIN_SANDBOX_MODE 不允许设为 subprocess/local）");
        }
        match probe_docker(&self.config.docker_bin).await {
            DockerStatus::Ready => {}
            DockerStatus::NotInstalled => {
                bail!(
                    "必须先安装并启动 Docker 沙盒环境才可使用（未找到 Docker CLI: {}），禁止宿主机本地运行",
                    self.config.docker_bin
                );
            }
            DockerStatus::DaemonUnavailable(reason) => {
                bail!("必须先启动 Docker 沙盒环境才可使用（Docker 守护进程未就绪: {reason}），禁止宿主机本地运行");
            }
        }
        ensure_sandbox_image(
            &self.config.docker_bin,
            &self.config.docker_image,
            self.config.pip_index_url.as_deref(),
        )
        .await?;
        let diag = self.probe_status().await;
        if !diag.ready {
            bail!("{}", diag.message);
        }
        Ok(diag)
    }

    /// 获取并创建指定任务的沙盒工作目录（用于预置只读输入资料，如论文 PDF）
    pub fn prepare_run_dir(&self, task_id: &str) -> Result<PathBuf> {
        let dir_path = resolve_run_dir(&self.config.work_dir, task_id)?;
        fs::create_dir_all(&dir_path).context("创建沙盒工作目录失败")?;
        Ok(dir_path)
    }

    /// 执行 Python 实验脚本（严格限定仅在 Docker 无网络隔离容器中运行）
    pub async fn run_python_experiment(&self, task_id: &str, python_code: &str) -> Result<SandboxResult> {
        self.run_python_experiment_with_timeout(task_id, python_code, self.config.timeout_secs)
            .await
    }

    /// 带显式超时上限在 Docker 容器中执行 Python 实验脚本
    pub async fn run_python_experiment_with_timeout(
        &self,
        task_id: &str,
        python_code: &str,
        timeout_secs: u64,
    ) -> Result<SandboxResult> {
        self.ensure_ready().await?;

        let dir_path = resolve_run_dir(&self.config.work_dir, task_id)?;
        fs::create_dir_all(&dir_path).context("创建沙盒工作目录失败")?;
        cleanup_artifacts(&dir_path);

        let script_path = dir_path.join("experiment.py");
        fs::write(&script_path, python_code).context("写入实验脚本失败")?;

        let abs_dir = fs::canonicalize(&dir_path).unwrap_or_else(|_| dir_path.clone());
        let abs_str = normalize_host_mount_path(&abs_dir);
        let effective_timeout = timeout_secs.max(5);

        let exec_res = self
            .run_in_docker(&abs_str, &abs_dir, effective_timeout)
            .await?;

        let generated_files = collect_generated_files(&dir_path);

        Ok(SandboxResult {
            mode: exec_res.mode,
            exit_code: exec_res.exit_code,
            stdout: exec_res.stdout,
            stderr: exec_res.stderr,
            generated_files,
            timed_out: exec_res.timed_out,
        })
    }

    async fn run_in_docker(
        &self,
        abs_host_dir: &str,
        abs_dir_path: &Path,
        timeout_secs: u64,
    ) -> Result<ExecOutcome> {
        let container_name = format!(
            "welkin-sb-{}-{}",
            std::process::id(),
            CONTAINER_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        println!(
            "    [WelkinSandbox] 正在启动无网络隔离 Docker 容器执行实验 (镜像: {})...",
            self.config.docker_image
        );

        let args = build_docker_run_args_inner(
            abs_host_dir,
            &self.config.docker_image,
            Some(&container_name),
            abs_dir_path,
        );
        let mut cmd = Command::new(&self.config.docker_bin);
        cmd.args(&args).kill_on_drop(true);
        let child = cmd
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .with_context(|| format!("启动 Docker 容器失败 (命令: {})", self.config.docker_bin))?;

        match tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output()).await {
            Ok(Ok(out)) => Ok(ExecOutcome {
                mode: "docker_container".to_string(),
                exit_code: out.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&out.stdout).to_string(),
                stderr: String::from_utf8_lossy(&out.stderr).to_string(),
                timed_out: false,
            }),
            Ok(Err(e)) => Err(e).context("等待 Docker 容器输出失败"),
            Err(_) => {
                let _ = Command::new(&self.config.docker_bin)
                    .args(["rm", "-f", &container_name])
                    .output()
                    .await;
                Ok(ExecOutcome {
                    mode: "docker_container".to_string(),
                    exit_code: -1,
                    stdout: String::new(),
                    stderr: format!("Docker 沙盒实验超时 ({timeout_secs}s)，已强制销毁容器 {container_name}"),
                    timed_out: true,
                })
            }
        }
    }
}

struct ExecOutcome {
    mode: String,
    exit_code: i32,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

fn read_non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn resolve_run_dir(work_dir: &str, task_id: &str) -> Result<PathBuf> {
    let mut path = PathBuf::from(work_dir);
    let mut pushed = 0usize;
    for comp in Path::new(task_id).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                let clean: String = s
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                if !clean.is_empty() && clean != "." && clean != ".." {
                    path.push(clean);
                    pushed += 1;
                }
            }
            Component::ParentDir | Component::Prefix(_) | Component::RootDir => {
                bail!("非法的沙盒任务路径: {task_id}");
            }
            Component::CurDir => {}
        }
    }
    if pushed == 0 {
        bail!("沙盒任务路径不能为空");
    }
    Ok(path)
}

fn cleanup_artifacts(dir_path: &Path) {
    if let Ok(entries) = fs::read_dir(dir_path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Some(ext) = p.extension().and_then(|s| s.to_str())
                && matches!(ext, "json" | "png" | "csv")
            {
                let _ = fs::remove_file(p);
            }
        }
    }
}

fn collect_generated_files(dir_path: &Path) -> Vec<String> {
    let mut generated_files = Vec::new();
    if let Ok(entries) = fs::read_dir(dir_path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Some(ext) = p.extension().and_then(|s| s.to_str())
                && matches!(ext, "json" | "png" | "csv")
            {
                generated_files.push(p.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    generated_files.sort();
    generated_files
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

async fn probe_docker(docker_bin: &str) -> DockerStatus {
    let mut cmd = Command::new(docker_bin);
    cmd.arg("info").kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(6), cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => DockerStatus::Ready,
        Ok(Ok(out)) => {
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let summary = msg.lines().next().unwrap_or("docker info failed").to_string();
            DockerStatus::DaemonUnavailable(summary)
        }
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => DockerStatus::NotInstalled,
        Ok(Err(err)) => DockerStatus::DaemonUnavailable(err.to_string()),
        Err(_) => DockerStatus::DaemonUnavailable("docker info 超时".to_string()),
    }
}

async fn inspect_docker_image(docker_bin: &str, image: &str) -> bool {
    Command::new(docker_bin)
        .args(["image", "inspect", image])
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
}

async fn ensure_sandbox_image(
    docker_bin: &str,
    image: &str,
    pip_index_url: Option<&str>,
) -> Result<()> {
    if inspect_docker_image(docker_bin, image).await {
        return Ok(());
    }

    let dockerfile = if Path::new("docker/Dockerfile.sandbox").exists() {
        Path::new("docker/Dockerfile.sandbox").to_path_buf()
    } else {
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docker/Dockerfile.sandbox"))
            .to_path_buf()
    };

    if !dockerfile.exists() {
        bail!("未找到沙盒构建文件 docker/Dockerfile.sandbox，且本地无镜像 {image}");
    }

    let context_dir = dockerfile.parent().unwrap_or_else(|| Path::new("."));
    println!(
        "    [WelkinSandbox] 本地未发现镜像 {image}，正在基于 {} 构建...",
        dockerfile.display()
    );
    let mut cmd = Command::new(docker_bin);
    cmd.args(["build", "-t", image, "-f"]).arg(&dockerfile);
    if let Some(index_url) = pip_index_url {
        cmd.args(["--build-arg", &format!("PIP_INDEX_URL={index_url}")]);
    }
    cmd.arg(context_dir).kill_on_drop(true);

    let build = cmd.output().await.context("执行 docker build 失败")?;
    if !build.status.success() {
        bail!(
            "构建 Docker 沙盒镜像 {image} 失败: {}",
            String::from_utf8_lossy(&build.stderr).trim()
        );
    }
    Ok(())
}

pub fn build_docker_run_args(abs_host_dir: &str, image: &str) -> Vec<String> {
    build_docker_run_args_inner(abs_host_dir, image, None, Path::new(abs_host_dir))
}

fn build_docker_run_args_inner(
    abs_host_dir: &str,
    image: &str,
    container_name: Option<&str>,
    _abs_dir_path: &Path,
) -> Vec<String> {
    let mut args = vec!["run".to_string(), "--rm".to_string()];
    if let Some(name) = container_name {
        args.push("--name".to_string());
        args.push(name.to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = fs::metadata(_abs_dir_path) {
            args.push("--user".to_string());
            args.push(format!("{}:{}", meta.uid(), meta.gid()));
        }
    }
    args.extend([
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
        "-e".to_string(),
        "HOME=/tmp".to_string(),
        "-v".to_string(),
        format!("{abs_host_dir}:/workspace"),
        "-w".to_string(),
        "/workspace".to_string(),
        image.to_string(),
        "python".to_string(),
        "experiment.py".to_string(),
    ]);
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sandbox_mode_rejects_local_subprocess() {
        assert!(SandboxMode::parse("docker").is_ok());
        assert!(SandboxMode::parse("auto").is_ok());
        assert!(SandboxMode::parse("subprocess").is_err());
        assert!(SandboxMode::parse("local").is_err());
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
    fn test_resolve_run_dir_blocks_traversal() {
        assert!(resolve_run_dir("output/sandbox", "exp-001/step-2").is_ok());
        assert!(resolve_run_dir("output/sandbox", "../escape").is_err());
        assert!(resolve_run_dir("output/sandbox", "").is_err());
    }

    #[tokio::test]
    async fn test_refuses_local_execution_when_docker_unavailable() {
        let temp_dir = std::env::temp_dir().join("welkin_sandbox_strict_docker_test");
        let _ = fs::remove_dir_all(&temp_dir);
        let sandbox = WelkinSandbox::with_config(SandboxConfig {
            work_dir: temp_dir.to_string_lossy().to_string(),
            docker_bin: "__nonexistent_docker_bin__".to_string(),
            docker_image: DEFAULT_SANDBOX_IMAGE.to_string(),
            timeout_secs: 30,
            pip_index_url: None,
            disallow_local: false,
        });
        let err = sandbox
            .run_python_experiment("step-docker", "print('hi')")
            .await
            .expect_err("must fail instead of falling back to local execution");
        assert!(err.to_string().contains("Docker"));
        assert!(!temp_dir.join("step-docker").exists());
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn test_probe_status_not_ready_when_docker_missing() {
        let sandbox = WelkinSandbox::with_config(SandboxConfig {
            work_dir: "output/sandbox".to_string(),
            docker_bin: "__nonexistent_docker_bin__".to_string(),
            docker_image: DEFAULT_SANDBOX_IMAGE.to_string(),
            timeout_secs: 30,
            pip_index_url: None,
            disallow_local: false,
        });
        let diag = sandbox.probe_status().await;
        assert!(!diag.ready);
        assert!(!diag.docker_available);
    }

    #[test]
    fn test_cleanup_and_collect_artifacts() {
        let temp_dir = std::env::temp_dir().join("welkin_sandbox_cleanup_test");
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();
        fs::write(temp_dir.join("metrics.json"), "{}").unwrap();
        fs::write(temp_dir.join("benchmark.png"), "png").unwrap();
        fs::write(temp_dir.join("notes.txt"), "keep").unwrap();

        assert_eq!(collect_generated_files(&temp_dir).len(), 2);
        cleanup_artifacts(&temp_dir);
        assert!(collect_generated_files(&temp_dir).is_empty());
        assert!(temp_dir.join("notes.txt").exists());
        let _ = fs::remove_dir_all(&temp_dir);
    }
}
