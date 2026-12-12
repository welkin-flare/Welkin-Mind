# Maintain.md — Welkin-Mind 多人协作与维护指南

本文档面向参与 **Welkin-Mind** 研发、运维与 Code Review 的协作者，说明项目架构边界、本地联调环境、分支与提交规范、发版前检查清单以及常见故障排查方法。

---

## 1. 架构与模块职责边界

项目采用 **Rust Cargo Workspace 后端 + 独立 Vue 3/Vite 前端 + Docker 隔离沙盒** 架构：

| 模块 | 路径 | 核心职责 | 关键约束 |
| :--- | :--- | :--- | :--- |
| **welkin-core** | [crates/welkin-core/src/lib.rs](crates/welkin-core/src/lib.rs) | `ResearchState`、`SubTask`、`TaskStatus` 状态机、`Budget` 三重熔断器、前向 SHA-256 `TraceEntry` 账本与 `verify_ledger_integrity()` | 账本写入仅允许追加，禁止修改历史事件哈希链 |
| **welkin-lit** | [crates/welkin-lit/src/lib.rs](crates/welkin-lit/src/lib.rs) | `WelkinCatch` 文献引擎：本地 `papers/` PDF 解析（[parse_pdf.py](python-workers/parse_pdf.py)）、`is_local_card_relevant` 相关性校验（$\lceil 3/4 \rceil$ 阈值）、arXiv Atom 1.0 API（`export.arxiv.org/api/query`）、Crossref 备用、PDF 下载及 `%PDF-` 校验 | 严禁在检索词为空时放行无关本地 PDF；PDF 下载必须校验 `%PDF-` 头 |
| **welkin-sandbox** | [crates/welkin-sandbox/src/lib.rs](crates/welkin-sandbox/src/lib.rs) | 强制 Docker 隔离执行器（默认镜像 `welkin-sandbox:py311-v2`）：`probe_status`、`ensure_ready`、异步超时控制与超时后 `docker rm -f` 清理 | **严禁降级到本地宿主机执行**；容器必须保持 `--network none --cap-drop ALL --security-opt no-new-privileges` |
| **welkin-orchestrator** | [crates/welkin-orchestrator/src/lib.rs](crates/welkin-orchestrator/src/lib.rs) | 任务规划（Planner）、关键词中英翻译、沙盒论文 PDF 摘图调度（`pymupdf` 三级摘图）、`run_verifier`（JSON/PNG 魔数校验）、`synthesize_latex_report`（`sanitize_tex` 修复 JSON 单反斜杠污染） | 严禁为理论课题硬编造柱状图指标；严禁回退到与课题无关的固定关键词 |
| **welkin-server** | [crates/welkin-server/src/main.rs](crates/welkin-server/src/main.rs) | Axum 0.8 HTTP 服务（`127.0.0.1:3000`）：`/api/start`、`/api/approve`、`/api/status`、`/api/sandbox/refresh`、`/api/sandbox/prepare`；`/output` 与 `/papers` 静态托管；自动托管 `frontend/dist`（缺失时回退 [workbench.html](crates/welkin-server/src/workbench.html)） | 禁止在 `MutexGuard` 锁内跨 `.await` 调用长耗时操作；新任务必须递增 `run_generation` 防止旧协程竞态覆盖 |
| **frontend** | [frontend/](frontend/) | Vue 3 + Vite + TypeScript 独立前端（遵循 [Design.md](Design.md) 规范） | 开发态通过 `vite.config.ts` 代理至 `127.0.0.1:3000`；发版须重新执行 `npm run build` |
| **docker & scripts** | [docker/](docker/)、[scripts/](scripts/) | 沙盒镜像定义（`Dockerfile.sandbox`、`requirements.sandbox.txt`）及一键初始化脚本 | 依赖变更需同步升级默认镜像标签 |

---

## 2. 开发环境准备

### 基础依赖
- **Rust 工具链**：支持 Edition 2024 的 `rustc` / `cargo`（Windows 下需安装 Visual Studio 2022 C++ Build Tools）。
- **Docker 环境（强制要求）**：Docker Desktop 或 Docker Engine（必须已启动，确保 `docker info` 正常返回）。
- **Node.js**：Node.js 20/22+ 与 npm（用于构建和调试 `frontend/`）。
- **本地模型服务**：Ollama（默认 `http://localhost:11434`，默认模型 `qwen2.5:3b`）。
- **Python（用于 `parse_pdf.py`）**：宿主机 Python 环境中建议安装 `pdfplumber`（或 `pymupdf`）以解析 `papers/` 下的本地 PDF。

### 环境变量参考
| 变量名 | 默认值 | 说明 |
| :--- | :--- | :--- |
| `OLLAMA_URL` | `http://localhost:11434` | Ollama 服务地址 |
| `OLLAMA_MODEL` | `qwen2.5:3b` | 编排与文献提炼所用本地模型 |
| `WELKIN_SANDBOX_IMAGE` | `welkin-sandbox:py311-v2` | Docker 沙盒镜像名 |
| `WELKIN_DOCKER_BIN` | 自动探测 | 自定义 `docker` 可执行文件路径 |
| `WELKIN_PIP_INDEX_URL` | 无 | 构建沙盒镜像时透传的 `PIP_INDEX_URL`（如清华 PyPI 源） |
| `WELKIN_SANDBOX_TIMEOUT_SECS` | `120` | 单次沙盒容器执行超时时间（秒） |
| `WELKIN_SANDBOX_MODE` | `docker` | 仅允许 `docker` / `auto`；设为 `subprocess` / `local` 会被拒绝 |
| `WELKIN_PYTHON` | 自动探测 | 本地 `parse_pdf.py` 优先使用的 Python 路径 |

### 首次启动流程
```powershell
# 1. 初始化并验证 Docker 沙盒镜像
.\scripts\setup-sandbox.ps1          # Linux/macOS: bash scripts/setup-sandbox.sh

# 2. 安装前端依赖并构建产物（若使用单端口 3000 访问）
cd frontend
npm install --ignore-scripts         # 跳过 @aslanonur/liquid-glass-vue 缺失 nuxt 的 postinstall
npm run build
cd ..

# 3. 启动后端服务
cargo run -p welkin-server

# 4. 如需前后端分离热更新调试（另开终端）
cd frontend; npm run dev             # 访问 http://localhost:5173
```

---

## 3. 多人协作工作流与提交规范

### 分支与提交约定
- **分支策略**：`main` 保持可发布稳定状态；多人按特性/修复拉取独立分支（如 `feat/<模块>-<简述>`、`fix/<问题>` 或专题分支如 `QwenBased`），通过 PR 合并，禁止直接在 `main` 强推（force push）。
- **提交信息（Conventional Commits）**：
  - `feat(scope): ...` 新功能
  - `fix(scope): ...` Bug 修复
  - `docs: ...` 文档更新（含 `README.md`、`Design.md`、`Maintain.md`）
  - `refactor(scope): ...` 重构
  - `chore: ...` 构建/依赖/脚本调整
- **忽略产物（禁止提交）**：`.gitignore` 已屏蔽 `/target`、`/output/`、`/papers/*.pdf`、`/frontend/node_modules/`、`/frontend/dist/` 与 `*.tsbuildinfo`，提交前务必用 `git status` 确认无运行产物或临时文件混入。

### PR 合并前强制检查清单（CI / 本地必跑）
1. **Rust 静态检查与全量测试**：
   ```powershell
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
   要求零 Clippy 警告、全部单元测试通过（当前 24 项）。
2. **前端类型检查与构建**：
   ```powershell
   cd frontend
   npm run build
   ```
   如涉及样式、排版或交互改动，必须同步对照 [Design.md](Design.md) 自检并更新规范。
3. **沙盒镜像变更验证**：若修改了 [Dockerfile.sandbox](docker/Dockerfile.sandbox) 或 [requirements.sandbox.txt](docker/requirements.sandbox.txt)，必须在本地完整跑通 `setup-sandbox.ps1` / `setup-sandbox.sh`。

---

## 4. 关键变更维护指南

### 4.1 升级 Docker 沙盒依赖
1. 编辑 [docker/requirements.sandbox.txt](docker/requirements.sandbox.txt) 锁定新包版本范围。
2. 将默认镜像标签（例如从 `welkin-sandbox:py311-v2` 升为 `v3`）同步更新到以下 4 处：
   - `DEFAULT_SANDBOX_IMAGE`（[crates/welkin-sandbox/src/lib.rs](crates/welkin-sandbox/src/lib.rs)）
   - [scripts/setup-sandbox.ps1](scripts/setup-sandbox.ps1)
   - [scripts/setup-sandbox.sh](scripts/setup-sandbox.sh)
   - [README.md](README.md) 与本文档环境变量表
3. 更新脚本中的 `python -c "import ..."` 自检语句，并在 PR 说明中提醒团队成员重建镜像。

### 4.2 新增前后端 API 接口
1. 在 [crates/welkin-server/src/main.rs](crates/welkin-server/src/main.rs) 注册 Axum 路由（保持状态锁释放后再 `.await` 外部 IO）。
2. 若新增静态路径前缀（非 `/api`、`/output`、`/papers`），同步补充到 [frontend/vite.config.ts](frontend/vite.config.ts) 的 `server.proxy` 中。
3. 同步更新 [frontend/src/types.ts](frontend/src/types.ts) 中的 TypeScript 接口类型，确保 `vue-tsc -b` 严格模式通过。

### 4.3 调整文献解析与摘要提示词
- `welkin-orchestrator` 中的 `qwen2.5:3b` 对 JSON 转义与提示词较敏感：修改提示词后需检查 `parse_search_query_from_json` 容错逻辑，以及 `sanitize_tex` / `recover_json_corrupted_tex` 是否仍能正确保护 `\cite{...}` 与转义 `% _ & #`。

---

## 5. 常见故障排查

| 现象 | 原因 | 解决方案 |
| :--- | :--- | :--- |
| 前端顶部黄色门禁提示“Docker 守护进程未就绪” | Docker Desktop 未启动或管道未就绪 | 启动 Docker Desktop，待 `docker info` 正常后点击页面 **“刷新环境”** |
| 前端提示“Docker 已启动，需构建新版沙盒镜像” | 沙盒镜像标签已升级但本地尚未构建 | 点击页面 **“构建沙盒镜像”** 或在终端运行 `.\scripts\setup-sandbox.ps1` |
| `npm install` 报 `'nuxt' is not recognized` | `@aslanonur/liquid-glass-vue@1.1.3` 包内残留了 `postinstall: nuxt prepare` | 使用 `npm install --ignore-scripts` 安装（`esbuild` 二进制已在 `@esbuild/win32-x64` 中预编译，如遇缺失可单跑 `node node_modules/esbuild/install.js`） |
| 沙盒摘图报错“未获取到可摘取图像的论文 PDF” | 本地 `papers/` 无匹配 PDF 且在线下载 arXiv PDF 失败 | 检查当前网络/代理能否访问 `arxiv.org`，或将目标论文 PDF 放入 `papers/` 目录 |
| Windows 下 `cargo test` 报 `linker link.exe not found` | 终端未加载 MSVC 构建环境变量 | 使用“Developer Command Prompt for VS 2022”或先执行 `vcvars64.bat` 后再编译 |
| 本地 PDF 解析提示缺失依赖 | 命中了 `WindowsApps\python.exe` 或 Python 环境缺少 `pdfplumber` | 设置 `WELKIN_PYTHON` 指向已安装 `pdfplumber` 的 Conda/Python 解释器 |

## Math 模块维护

Lean 固定为 4.24.0，工具链、架构和发行包 SHA-256 在 `scripts/setup-lean.py` 中维护。修改版本时同步更新镜像标签、编辑器版本提示和文档。使用 `python scripts/setup-lean.py` 构建镜像并在无网络容器内运行算术自检。升级后还应从 Math 页验证三个示例，并确认把 `1 + 1 = 2` 改成 `1 + 1 = 3` 后返回 Lean 的错误。

| 接口 | 用途 |
| --- | --- |
| `GET /api/skills` | 读取并验证已启用的技能，默认读取 `skills/catalog.json`，可用 `WELKIN_SKILLS_DIR` 指向独立仓库 |
| `POST /api/math/suggest` | 接收 `goal` 和可选的 `skill_id`，调用原有 Ollama 客户端生成 `proof` 草稿 |
| `POST /api/math/verify` | 接收 `goal`、`proof`，返回 `verified`、`diagnostics`；Lean 拒绝证明时返回 HTTP 200 和 `verified: false` |

输入范围在 `welkin-orchestrator/src/math.rs` 定义。通过校验的命题包装成一个显式要求类型为 Prop 的定理，自动隐式变量关闭。验证器仅放行列出的证明策略。HTTP 422 表示输入超出支持范围，429 表示并发已满，503 表示容器或运行环境未完成检查。源码通过标准输入送进只读、无网络、无宿主机挂载的非特权容器。单次验证最多使用一个 CPU、768 MiB 内存和 60 秒，支持通过 `WELKIN_SANDBOX_TIMEOUT_SECS` 缩短时限。Math 使用独立镜像，可独立于论文实验沙盒初始化。
