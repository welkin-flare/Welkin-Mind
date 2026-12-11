# Welkin-Mind
The agent to help your learn better.

## 前置要求：必须启动 Docker 沙盒环境

基于安全隔离策略，**使用 Welkin-Mind 前必须先启动 Docker 沙盒环境，禁止在宿主机本地直接执行实验脚本**。

### 1. 一键初始化与校验沙盒镜像

- **Windows (PowerShell)**：
  ```powershell
  .\scripts\setup-sandbox.ps1
  # 可选：指定国内 PyPI 镜像源加速构建
  # .\scripts\setup-sandbox.ps1 -PipIndexUrl https://pypi.tuna.tsinghua.edu.cn/simple
  ```
- **Linux / macOS**：
  ```bash
  bash scripts/setup-sandbox.sh
  # 可选镜像加速：
  # WELKIN_PIP_INDEX_URL=https://pypi.tuna.tsinghua.edu.cn/simple bash scripts/setup-sandbox.sh
  ```

### 2. 启动后端与 Vue 3 前端（前后端分离）

- **启动 Rust 后端（默认监听 `http://127.0.0.1:3000`）**：
  ```powershell
  cargo run -p welkin-server
  ```
- **方式 A：独立启动 Vue 3 + Vite 开发前端（推荐开发使用，端口 `5173`，自动代理 `/api`、`/output`、`/papers` 到后端 `3000`）**：
  ```powershell
  cd frontend
  npm install --ignore-scripts
  npm run dev
  ```
  浏览器打开 `http://localhost:5173`。
- **方式 B：构建前端静态产物并由 `welkin-server` 直接托管（端口 `3000`）**：
  ```powershell
  cd frontend
  npm run build
  ```
  当 `frontend/dist/index.html` 存在时，`welkin-server` 会自动将其作为前端页面托管在 `http://localhost:3000`；若未构建则回退内置控制台页面。

### 前端设计规范（App Craft Clear）
独立前端位于 [frontend/](frontend/)，按 `GitUser-Ov/app-craft-clear` 规范构建：
- Z0 自然天光柔底 + Z1 安静磨砂阅读卡 + Z2 带微噪点的侧栏/设置浮窗 + Z3 表镜无色切割液态玻璃按钮（`45°` 1px 切割亮棱 + 指针追光）。
- 4 档字号、4/8px 空间节奏、5 项视觉对齐与 100% 开源思源字体，采用单一 Google 护眼暖昼配色主题，并在右上角设置浮窗内置字号/行距/字距调节与降低透明度（`Reduce Transparency`）无障碍切换。

### 可选环境变量
- `WELKIN_SANDBOX_IMAGE`：容器镜像名，默认 `welkin-sandbox:py311-v2`
- `WELKIN_DOCKER_BIN`：自定义 `docker` 可执行文件路径
- `WELKIN_PIP_INDEX_URL`：自动构建镜像时传入的 `PIP_INDEX_URL` 加速源
- `WELKIN_SANDBOX_TIMEOUT_SECS`：单次沙盒执行超时秒数（默认 `120`）
- `WELKIN_SANDBOX_MODE`：仅允许 `docker` / `auto`（若设为 `subprocess` 或 `local` 将被安全策略拒绝）
