# Welkin-Mind
The agent to help your learn better.

## Docker 沙盒运行配置

`WelkinSandbox` 支持无网络隔离容器模式（`docker_container`）与本地隔离进程降级模式（`isolated_subprocess`）：

- 手动构建沙盒镜像（预装 `matplotlib`、`numpy`、`pdfplumber`）：
  ```bash
  docker build -t welkin-sandbox:py311 -f docker/Dockerfile.sandbox docker
  ```
- 环境变量配置（均可选）：
  - `WELKIN_SANDBOX_MODE`：`auto`（默认，优先 Docker，不可用时自动降级本地子进程）/ `docker`（强制使用 Docker）/ `subprocess`（强制本地子进程）
  - `WELKIN_SANDBOX_IMAGE`：容器镜像名，默认 `welkin-sandbox:py311`（检测到本地不存在且 Docker 已启动时会自动基于 `docker/Dockerfile.sandbox` 构建）
  - `WELKIN_DOCKER_BIN`：自定义 `docker` 可执行文件路径
