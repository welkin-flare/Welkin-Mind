# Design.md — Welkin-Mind 前端设计规范

本文档是 **Welkin-Mind** 前端界面（主要为 [frontend/](frontend/)，同时约束回退页 [workbench.html](crates/welkin-server/src/workbench.html)）的视觉、材质、排版、动效与安全规范唯一事实来源（Source of Truth）。多人协作或引入新页面/组件时，须严格遵守并在同一 PR 中同步更新本文档。

---

## 1. Visual Theme & Atmosphere（视觉基调与氛围）

- **美学定位**：**Google 护眼暖昼 × App Craft Clear（V5C 表镜无色切割液态玻璃 × 双玻璃分层）**。
- **情绪与密度**：克制、通透、久看不累的桌面级科研工作台。以接近护眼纸面的暖白为阅读基底，仅以低浓度天光流动和克制的 Google 四色语义点缀关键状态与控件。
- **唯一主题原则**：**全局仅维护一套统一护眼暖昼主题**，不提供多套主题皮肤切换，确保全团队开发与审阅时的视觉一致性。
- **核心特征**：
  1. 严格区分 **Z0 天光底 / Z1 阅读卡 / Z2 毛玻璃 / Z3 表镜无色液态玻璃** 四层材质，严禁玻璃叠玻璃。
  2. 4/8px 严格空间标尺与 5 项肉眼级视觉对齐补偿。
  3. 仅使用 100% 开源思源字体与等线宽线性 SVG 矢量图标。

---

## 2. Color Palette & Roles（色彩体系与职责）

所有色值定义于 [frontend/src/style.css](frontend/src/style.css) 的 `:root`：

| 角色 | Token / 色值 | 使用场景 |
| :--- | :--- | :--- |
| **背景画布（Z0）** | `--desk-bg: #F4F3EE` | 桌面主背景纸感底色 |
| **主窗口壳（Z0）** | `--mica-bg: rgba(252, 251, 247, 0.72)` | `.win-shell` 窗口基底（实底降级 `--mica-solid: #F7F5EE`） |
| **侧栏毛玻璃（Z2）** | `--rail-bg: rgba(248, 246, 239, 0.62)` | 左侧连续导航栏 |
| **内容阅读卡（Z1）** | `--card-bg: rgba(255, 254, 250, 0.78)` | 80%+ 面积的常规信息卡片（实底 `--card-solid: #FFFEFA`） |
| **内嵌微差底** | `--inner-tint: rgba(26, 115, 232, 0.04)` | 统计小格、输入框、图廊卡片底色（替代冗余内边框） |
| **主墨色 / 次墨色** | `--ink-1: #202124` / `--ink-2: #4A4E54` / `--ink-3: #5F6368` | Google Material 中性深灰文字层级 |
| **Google Blue（主强调）** | `--accent: #1A73E8`（`--g-blue`） | 激活导航、链接、进度条、按钮追光与图标主色 |
| **Google Green（完成/就绪）** | `--emerald: #1E8E3E`（`--g-green`） | 沙盒就绪、人工审批、已完成状态徽章 |
| **Google Yellow（门禁/暖光）** | `--g-yellow: #F9AB00` / `--amber: #B06000` | 沙盒前置门禁警告、天光暖漫射 |
| **Google Red（异常/阻断）** | `--danger: #D93025`（`--g-red`） | 错误横幅、任务失败状态 |
| **细分隔线** | `--divider: rgba(60, 64, 67, 0.08)` | 卡片边框与列表单轴分隔线 |

### 色彩禁令
- **严禁** AI 紫粉高频雷区色（`#7C3AED`、`#A855F7`、`#EC4899` 等）。
- **严禁** 背景出现 `opacity >= 0.50` 的多团高饱和极光汤。

---

## 3. Material Layering（Z0–Z3 材质分层规范）

1. **Z0 天光底与纸纹**：`#F4F3EE` 叠 `.ambient-flow`（Google 蓝 `0.24` / 黄 `0.22` / 绿 `0.18` 低浓度漫射光场）与 `1.8%` 内联 SVG `feTurbulence` 细微纸纹。
2. **Z1 阅读面 / Z1.5 光学透镜**：
   - `.card` 使用安静磨砂暖白卡 + `1px solid var(--card-border)` + 双层轻柔自然影。
   - 全屏仅在“研究课题启动与进度”保留 **1 处** Z1.5 `.lens-hero` 光学透镜背景，其余卡片保持中性干净。
3. **Z2 标准毛玻璃**：`.left-rail` 与右上角 `.settings-popover` 使用 `blur(36–40px)` + `2.4%` SVG 微噪点颗粒（`--grain-op`），避免平滑塑料感。
4. **Z3 表镜无色切割液态玻璃（Scheme C）**：
   - 仅用于 `.lg-btn-accent`、`.lg-btn-clear`、`.lg-btn-emerald` 等顶层可操作胶囊按钮。
   - **静止透明、交互追光**：通过 `.lg-rim::before` 的 `1px` `mask-composite: exclude` 45° 对角亮棱勾出薄脆厚度；`pointermove` 实时更新 `--mx` / `--my` 触发径向追光。
   - **禁止** 在按钮或卡片上叠加宽幅厚白 `inset` 塑料枕头高光。

---

## 4. Typography & Optical Alignment（字体、排版与 5 项视觉对齐）

### 字体栈（100% 开源）
- 正文：`--font-sans: "Noto Sans SC", "Source Han Sans SC", sans-serif`
- 等宽：`--font-mono: "Noto Sans Mono", "Source Han Sans SC", monospace`
- 全局启用 `font-variant-numeric: tabular-nums` 保证数字刷新不抖动。
- **严禁** 出现闭源商业字体回退名（如 `Microsoft YaHei`、`Segoe UI`、`PingFang`、`SF Pro`、`Consolas`、`Arial` 等）及阻塞型外链字体 CDN `@import`。

### 四档字阶与用户可调参数
- **L1 唯一主角数字**：`52px`、`font-weight: 300`、`line-height: 1.02`、`letter-spacing: -0.04em`（`.h-num`）。
- **L2 标题**：页面标题 `24px` / 卡片标题 `16px`，统一单一字重 `600`。
- **L3 扫描正文**：由右上角设置浮窗控制，默认 `--user-font-size: 14.5px`、`--user-line-height: 1.6`、`--user-letter-spacing: 0.01em`（`localStorage` 键 `welkin_clear_prefs` 持久化）。
- **L4 辅助说明**：`12px`、`400`、`--ink-3`。

### 5 项肉眼级视觉对齐补偿
1. **大数字左拉 `-2px`**：`.h-num-row { margin-left: -2px; }` 抵消大字号左侧留白。
2. **启动三角右移 `+1px`**：`.play-tri { transform: translateX(1px); }` 校正视觉重心。
3. **胶囊按钮底抬 `1px` + 带图标左收紧**：`padding: 0 22px 1px;`，`.has-ico { padding-left: 18px; }`。
4. **数字与单位基线对齐**：`.h-num-row` 与 `.stat-val-row` 均使用 `align-items: baseline`。
5. **列表单轴左齐**：`.slot-ico` 固定 `20×20px`，任务分隔线从文字左缘 `left: 32px` 起笔；已完成任务禁止使用 `line-through` 删除横线，改用绿色对勾 + 标题 `opacity: 0.56` + 状态胶囊。

---

## 5. Motion & Interaction Grammar（流动感与微交互语法）

- **核心曲线**：`--ease-fluid: cubic-bezier(0.22, 1, 0.36, 1)`。
- **环境与窗口流动**：
  - `.ambient-flow` 执行 `18s` 轻柔循环漂移（`skylightFlow`）。
  - `.win-shell::after` 监听 `@pointermove="onShellPointer"` 更新 `--shell-mx` / `--shell-my` 产生克制的液态焦散光斑。
  - 预算进度条 `.progress-fill` 执行 `3.6s` 蓝绿渐变流光（`fluidBar`）。
- **路由/标签切换**：使用 `<Transition name="fluid-pane" mode="out-in">` 控制在 `180–220ms`（严禁超过 `350ms`）。
- **按压触觉反馈**：交互按钮统一配置 `:active { transform: scale(0.96); }`、`-webkit-tap-highlight-color: transparent`、`user-select: none`、`touch-action: manipulation`。
- **无障碍降级**：
  - `@media (prefers-reduced-motion: reduce)` 关闭所有背景漂移、流光与过渡动画。
  - `[data-reduce-transparency="true"]` 与 `@media (prefers-reduced-transparency: reduce)` 自动退回实底背景。

---

## 6. Layout, Scroll & Spacing Architecture（布局、滚动与 4/8px 间距）

- **4/8px 空间令牌**：`--sp-1: 4px`、`--sp-2: 8px`、`--sp-3: 12px`、`--sp-4: 16px`、`--sp-5: 20px`、`--sp-6: 24px`、`--sp-8: 32px`。
- **同心圆角与防套娃**：外窗 `24px` → 卡片 `20px` → 内嵌小格/输入框/图廊卡 `12px`（满足 $R_{inner} = \max(0, R_{outer} - Padding)$）；嵌套元素以 `--inner-tint` 色差承托，去双边框套娃。
- **桌面滚动契约**：
  - 桌面端（`> 960px`）：`.desktop-workbench` 锁定 `height: 100dvh; overflow: hidden`，`.win-shell` 使用 `height: 100%; min-height: 0; grid-template-rows: minmax(0, 1fr)`，`.main-pane` 与 `.left-rail` 必须声明 `min-height: 0`，确保 `.content-scroll`（`overflow-y: auto; overscroll-behavior: contain`）可顺畅响应鼠标滚轮。
  - 移动端（`<= 960px`）：自动切换为整页自然滚动，文本输入框字号抬升至 `16px` 防止移动端聚焦缩放。

---

## 7. Iconography, Copy & Security Constraints（图标、文案与安全）

- **100% 矢量 SVG 图标**：界面与浏览器 `<link rel="icon">` 全部采用统一线宽的内联 `<svg>`，**严禁**使用 Emoji 充当图标。
- **日常人话文案**：导航与标题使用清晰业务用语（“总览 / 文献证据 / 实验产物 / 报告与账本”），禁止在主界面展示物理或架构黑话。
- **XSS 与外链安全**：全模板使用 Vue 安全插值，严禁原始输入拼接 `innerHTML`；所有文献与产物外链必须经 `safeHref` 白名单校验（仅放行 `https://`、`http://`、`/papers/` 与 `/output/`）。

---

## 8. Do's and Don'ts（协作与审计红线）

- **DO**：
  - 保持新增间距、圆角、色彩全部引用 `:root` CSS 变量，不写魔法数字。
  - 保持动效仅操作 `transform` 与 `opacity`，并在 `prefers-reduced-motion` 下保持可见。
  - 修改 UI 后必须运行 `vue-tsc -b && vite build` 及 `app-craft-clear` 22 项体检（要求 **0 FAIL、得分 ≥ 92/100**）。
- **DON'T**：
  - 禁止加回暗黑/多主题切换、Emoji 图标、闭源字体名、或 `100vh`（必须用 `100dvh`）。
  - 禁止在未同步更新 `Design.md` 的情况下引入新的视觉层或主色值。

## Math 证明工作区

左栏以线性求和符号标识 Math。命题与证明步骤在同一张阅读卡上左对齐，编辑区使用全局等宽字体和用户行距。主操作为运行 Lean 验证，自动证明和智能体起草为次操作。结果紧随操作区显示，使用文字区分草稿、验证通过、证明未通过和服务错误；诊断保留 Lean 原始换行。技能选择与载入示例采用独立操作，便于在保留当前命题时更换智能体指导。
