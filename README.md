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

## Math · 数学证明

在仓库根目录运行以下命令。安装脚本使用 Python 3 标准库，从 Lean 官方发行版获取与 Docker 架构对应的工具链，校验 SHA-256 后构建独立镜像 `welkin-lean:4.24.0`。初次下载约 460 MB（amd64）；已有对应压缩包时可传入 `--archive 文件路径`。

```powershell
python scripts/setup-lean.py
npm.cmd ci --prefix frontend --ignore-scripts
npm.cmd run build --prefix frontend
cargo run -p welkin-server
```

Linux/macOS 使用 `python3` 和 `npm`。打开 http://localhost:3000，在左侧选择 **Math · 数学证明**。默认命题是 `(1 : Nat) + 1 = 2`，点击 **运行 Lean 验证** 即可检查 `rfl`。也可在技能库中选“蕴含与假设”，点击 **载入示例** 后逐行修改证明并重新验证。编辑命题或证明会清除上次验证结果。

只填写命题时，点击 **自动证明** 会让沙盒中的 Lean 使用 `grind` 搜索证明；成功后，编辑器会显示已验证的策略。**用智能体起草证明** 会调用现有的 `OLLAMA_URL` 和 `OLLAMA_MODEL`，为输入的形式命题生成策略草稿。核对草稿后点击 **运行 Lean 验证**。手写证明和内置示例只需要 Docker。当前支持 Lean 标准库中自然数、整数及命题逻辑的受限语法，支持的策略在编辑器下方列出。

默认技能清单位于 `skills/catalog.json`。要连接独立 Git 仓库 Welkin-Skills，在启动服务前设置 `$env:WELKIN_SKILLS_DIR = (Resolve-Path ../Welkin-Skills).Path`。维护者可增删技能、调整版本和启停状态；点击 **刷新技能** 即可读取最新目录。
