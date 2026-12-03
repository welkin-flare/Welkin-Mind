# Welkin-Mind
The agent to help your learn better.

## Introduction
**Welkin Mind** is a harness to assist you to learn in a more intelligent and more efficient way.

Before using the application, you need make sure the way you study from now on.
We don't recommend use Welkin Mind in the following studying ways:
  1. Just memorize material without thinking twice.
  2. Just in order to obey the steps instead of understanding them.
  3. Just to finish some task people told you to do rather than you really want to do.

Our goal to derive the product as an assist to help you learn more comfortably and you can modify it with our source code in the public repository by yourself.

## RoadMAP
We provide an MVP at the first, and will be adding more features in future.
You can choose MVP to DIY or choose one with more functions to use directly.

### MVP
[ 研究任务 / 课题 Prompt + 可选本地 PDF ]
                  │
                  ▼
┌──────────────────────────────────────────────────────────┐
│  1. Orchestrator 编排层（Planner → Executor → Verifier）  │
│     - 任务拆解 / 预算控制 / 人工审批门控（Human-in-Loop）   │
└───────────────┬──────────────────────────┬───────────────┘
                │                          │
                ▼                          ▼
┌─────────────────────────────┐  ┌─────────────────────────────┐
│  2. 文献与证据引擎            │  │  3. Docker 隔离沙盒执行器    │
│  - arXiv / OpenAlex /       │  │  - 独立容器跑 Python / Bash  │
│    Semantic Scholar 开放 API │  │  - 评测脚本 & 数据集只读挂载  │
│  - 支持本地合法 PDF 上传解析   │  │  - 产出真实指标 JSON 与图表  │
│    （docling / pdfplumber）  │  │  - 写入不可篡改 Trace 账本   │
│  - 输出结构化 Paper Card     │  │                             │
└───────────────┬─────────────┘  └──────────────┬──────────────┘
                │                               │
                └───────────────┬───────────────┘
                                ▼
┌──────────────────────────────────────────────────────────┐
│  4. 成果交付与回放工作台（Welkin Mind Workbench）          │
│     - 轨迹时间线回放（命令 / 文件 Diff / 日志 / 中间图表）   │
│     - 自动生成带真实 BibTeX 的 LaTeX 工程并编译 PDF         │
│     - 源码与 PDF 并排预览 + 一键打包导出                    │
└──────────────────────────────────────────────────────────┘

## Hope
Hope this product will help you...
