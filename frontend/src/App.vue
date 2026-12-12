<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import type { PaperCard, StatusResp, SubTask } from './types'
import MathPanel from './MathPanel.vue'

type TabId = 'overview' | 'papers' | 'artifacts' | 'report' | 'math'

const activeTab = ref<TabId>('overview')
const promptInput = ref('对比小参数语言模型与大模型在科研文献信息提取中的准确率与延迟差异')
const statusData = ref<StatusResp | null>(null)
const startError = ref('')
const isPreparing = ref(false)
const copyLabel = ref('复制源码')
const settingsOpen = ref(false)
const chartVersion = ref(Date.now())
const lastPngSignature = ref('')
const figureMetaMap = ref<Record<string, { paper_title?: string; page?: number; kind?: string; caption?: string }>>({})
const lastMetricsPath = ref('')

// Typography & Accessibility Settings (Single Unified Theme, persisted to localStorage)
const reduceTransparency = ref(false)
const fontSize = ref('14.5px')
const lineHeight = ref('1.6')
const letterSpacing = ref('0.01em')

let pollTimer: number | null = null

const state = computed(() => statusData.value?.state ?? null)
const sandboxStatus = computed(() => statusData.value?.sandbox_status ?? null)
const localPdfs = computed(() => statusData.value?.local_pdfs ?? [])
const paperCards = computed<PaperCard[]>(() => state.value?.paper_cards ?? [])
const artifacts = computed<string[]>(() => state.value?.artifacts ?? [])
const traceLedger = computed(() => state.value?.trace_ledger ?? [])
const reversedTrace = computed(() => [...traceLedger.value].reverse())
const doneCount = computed(() => state.value?.plan.filter((t) => t.status.state === 'done').length ?? 0)

const pngArtifacts = computed(() =>
  artifacts.value
    .filter((a) => a.endsWith('.png'))
    .map((a) => ({
      path: a,
      name: fileName(a),
      url: artifactHref(a),
      meta: figureMetaMap.value[fileName(a)] ?? null,
    }))
)

const tabTitle = computed(() => {
  switch (activeTab.value) {
    case 'math':
      return 'Math · 命题证明'
    case 'overview':
      return '研究工作台'
    case 'papers':
      return '文献证据'
    case 'artifacts':
      return '实验产物'
    case 'report':
      return '报告与账本'
  }
})

function safeHref(raw?: string | null): string {
  if (typeof raw !== 'string') return ''
  const trimmed = raw.trim()
  if (trimmed.startsWith('https://') || trimmed.startsWith('http://') || trimmed.startsWith('/papers/')) {
    return trimmed
  }
  return ''
}

function artifactHref(path: string): string {
  return '/' + path.replace(/\\/g, '/').replace(/^\.?\//, '')
}

function fileName(path: string): string {
  return path.replace(/\\/g, '/').split('/').pop() || path
}

function pdfHref(path: string): string {
  return '/papers/' + encodeURIComponent(fileName(path))
}

function statusText(task: SubTask): string {
  switch (task.status.state) {
    case 'pending':
      return '待执行'
    case 'awaiting_approval':
      return '待审批'
    case 'approved':
      return '已批准'
    case 'running':
      return '执行中'
    case 'verifying':
      return '核验中'
    case 'done':
      return '已完成'
    case 'failed':
      return '失败'
  }
}

function statusPillClass(task: SubTask): string {
  if (task.status.state === 'done') return 'done'
  if (task.status.state === 'awaiting_approval') return 'waiting'
  if (task.status.state === 'failed') return 'failed'
  return ''
}

function workerLabel(worker: SubTask['worker']): string {
  return worker === 'literature_engine' ? '文献引擎' : '隔离沙盒'
}

function pct(used: number, max: number): string {
  if (!max || max <= 0) return '0%'
  return `${Math.min(100, Math.round((used / max) * 100))}%`
}

function onPointerGlow(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement | null
  if (!el) return
  const r = el.getBoundingClientRect()
  el.style.setProperty('--mx', `${(e.clientX - r.left).toFixed(1)}px`)
  el.style.setProperty('--my', `${(e.clientY - r.top).toFixed(1)}px`)
}

function onShellPointer(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement | null
  if (!el) return
  const r = el.getBoundingClientRect()
  el.style.setProperty('--shell-mx', `${(e.clientX - r.left).toFixed(1)}px`)
  el.style.setProperty('--shell-my', `${(e.clientY - r.top).toFixed(1)}px`)
}

function applyAppearance() {
  const docEl = document.documentElement
  docEl.setAttribute('data-reduce-transparency', reduceTransparency.value ? 'true' : 'false')
  docEl.style.setProperty('--user-font-size', fontSize.value)
  docEl.style.setProperty('--user-line-height', lineHeight.value)
  docEl.style.setProperty('--user-letter-spacing', letterSpacing.value)
  try {
    localStorage.setItem(
      'welkin_clear_prefs',
      JSON.stringify({
        reduceTransparency: reduceTransparency.value,
        fontSize: fontSize.value,
        lineHeight: lineHeight.value,
        letterSpacing: letterSpacing.value,
      })
    )
  } catch {
    // ignore storage errors
  }
}

function resetAppearance() {
  reduceTransparency.value = false
  fontSize.value = '14.5px'
  lineHeight.value = '1.6'
  letterSpacing.value = '0.01em'
  applyAppearance()
}

function loadAppearance() {
  try {
    const raw = localStorage.getItem('welkin_clear_prefs')
    if (!raw) return
    const saved = JSON.parse(raw)
    if (typeof saved.reduceTransparency === 'boolean') reduceTransparency.value = saved.reduceTransparency
    if (typeof saved.fontSize === 'string') fontSize.value = saved.fontSize
    if (typeof saved.lineHeight === 'string') lineHeight.value = saved.lineHeight
    if (typeof saved.letterSpacing === 'string') letterSpacing.value = saved.letterSpacing
  } catch {
    // ignore invalid stored prefs
  }
  applyAppearance()
}

async function fetchStatus() {
  try {
    const res = await fetch('/api/status')
    if (!res.ok) return
    const data: StatusResp = await res.json()
    statusData.value = data
    const pngList = data.state?.artifacts.filter((a) => a.endsWith('.png')) ?? []
    const sig = pngList.join('|')
    if (sig && sig !== lastPngSignature.value) {
      lastPngSignature.value = sig
      chartVersion.value = Date.now()
    } else if (!sig) {
      lastPngSignature.value = ''
    }

    const metricsPath = data.state?.artifacts.find((a) => a.endsWith('metrics.json')) ?? ''
    if (metricsPath && metricsPath !== lastMetricsPath.value) {
      lastMetricsPath.value = metricsPath
      try {
        const mRes = await fetch(`${artifactHref(metricsPath)}?t=${Date.now()}`)
        if (mRes.ok) {
          const mJson = await mRes.json()
          const nextMap: Record<string, { paper_title?: string; page?: number; kind?: string; caption?: string }> = {}
          if (Array.isArray(mJson.figures)) {
            for (const f of mJson.figures) {
              if (f && typeof f.file === 'string') {
                nextMap[f.file] = f
              }
            }
          }
          figureMetaMap.value = nextMap
        }
      } catch {
        // ignore metrics fetch errors
      }
    } else if (!metricsPath) {
      lastMetricsPath.value = ''
      figureMetaMap.value = {}
    }
  } catch {
    // ignore transient poll failures
  }
}

async function startResearch() {
  const prompt = promptInput.value.trim()
  if (!prompt) return
  startError.value = ''
  lastPngSignature.value = ''
  lastMetricsPath.value = ''
  figureMetaMap.value = {}
  const res = await fetch('/api/start', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ prompt }),
  })
  const data = await res.json().catch(() => ({}))
  if (!res.ok || data.ok === false) {
    startError.value = data.error || '必须先启动 Docker 沙盒环境才可使用，禁止本地运行'
    await fetchStatus()
    return
  }
  await fetchStatus()
}

async function approveTask() {
  startError.value = ''
  const res = await fetch('/api/approve', { method: 'POST' })
  const data = await res.json().catch(() => ({}))
  if (!res.ok || data.ok === false) {
    startError.value = data.error || 'Docker 沙盒未就绪，无法继续执行'
  }
  await fetchStatus()
}

async function refreshSandbox() {
  startError.value = ''
  await fetch('/api/sandbox/refresh', { method: 'POST' })
  await fetchStatus()
}

async function prepareSandbox() {
  isPreparing.value = true
  startError.value = ''
  try {
    const res = await fetch('/api/sandbox/prepare', { method: 'POST' })
    const data = await res.json().catch(() => ({}))
    if (!res.ok || data.ok === false) {
      startError.value = data.error || '构建沙盒镜像失败，请确认 Docker 已启动'
    }
  } finally {
    isPreparing.value = false
    await fetchStatus()
  }
}

async function copyLatex() {
  const text = statusData.value?.latex_report
  if (!text) return
  try {
    await navigator.clipboard.writeText(text)
    copyLabel.value = '已复制'
  } catch {
    copyLabel.value = '复制失败'
  }
  window.setTimeout(() => {
    copyLabel.value = '复制源码'
  }, 1500)
}

onMounted(() => {
  loadAppearance()
  fetchStatus()
  pollTimer = window.setInterval(fetchStatus, 1200)
})

onUnmounted(() => {
  if (pollTimer !== null) {
    window.clearInterval(pollTimer)
  }
})
</script>

<template>
  <div class="desktop-workbench">
    <div class="ambient-flow" aria-hidden="true"></div>
    <div class="win-shell" @pointermove="onShellPointer">
      <!-- Z2 Left Acrylic Navigation Rail -->
      <aside class="left-rail" aria-label="主导航">
        <div class="brand-row">
          <div class="brand-mark" aria-hidden="true">
            <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
              <path d="M12 3L4 19h16L12 3z" />
              <path d="M12 3v16" />
            </svg>
          </div>
          <div>
            <div class="brand-title">Welkin-Mind</div>
            <div class="brand-sub">可审计科研工作台</div>
          </div>
        </div>

        <nav class="nav-list">
          <button
            type="button"
            class="nav-item"
            :class="{ active: activeTab === 'overview' }"
            @click="activeTab = 'overview'"
          >
            <span class="nav-left">
              <span class="nav-ico" aria-hidden="true">
                <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
                  <rect x="3" y="3" width="7" height="7" rx="1.5" />
                  <rect x="14" y="3" width="7" height="7" rx="1.5" />
                  <rect x="3" y="14" width="7" height="7" rx="1.5" />
                  <rect x="14" y="14" width="7" height="7" rx="1.5" />
                </svg>
              </span>
              <span>总览</span>
            </span>
            <span class="nav-badge">{{ state?.plan.length ?? 0 }}</span>
          </button>

          <button
            type="button"
            class="nav-item"
            :class="{ active: activeTab === 'papers' }"
            @click="activeTab = 'papers'"
          >
            <span class="nav-left">
              <span class="nav-ico" aria-hidden="true">
                <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20" />
                  <path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z" />
                </svg>
              </span>
              <span>文献证据</span>
            </span>
            <span class="nav-badge">{{ paperCards.length }}</span>
          </button>

          <button
            type="button"
            class="nav-item"
            :class="{ active: activeTab === 'artifacts' }"
            @click="activeTab = 'artifacts'"
          >
            <span class="nav-left">
              <span class="nav-ico" aria-hidden="true">
                <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M3 3v18h18" />
                  <path d="M7 15l4-4 4 3 5-6" />
                </svg>
              </span>
              <span>实验产物</span>
            </span>
            <span class="nav-badge">{{ artifacts.length }}</span>
          </button>

          <button
            type="button"
            class="nav-item"
            :class="{ active: activeTab === 'report' }"
            @click="activeTab = 'report'"
          >
            <span class="nav-left">
              <span class="nav-ico" aria-hidden="true">
                <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
                  <path d="M14 2v6h6" />
                  <path d="M8 13h8" />
                  <path d="M8 17h5" />
                </svg>
              </span>
              <span>报告与账本</span>
            </span>
            <span class="nav-badge">{{ traceLedger.length }}</span>
          </button>
          <button type="button" class="nav-item" :class="{ active: activeTab === 'math' }"
            :aria-current="activeTab === 'math' ? 'page' : undefined" @click="activeTab = 'math'">
            <span class="nav-left">
              <span class="nav-ico" aria-hidden="true">
                <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M18 6V4H6l7 8-7 8h12v-2" />
                </svg>
              </span>
              <span>Math · 数学证明</span>
            </span>
          </button>
        </nav>

        <div class="rail-footer">
          <div class="rail-status-line">
            <span class="rail-status-ico" :class="sandboxStatus?.ready ? 'ready' : 'blocked'" aria-hidden="true">
              <svg v-if="sandboxStatus?.ready" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
                <polyline points="9 12 11 14 15 10" />
              </svg>
              <svg v-else width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
                <line x1="12" y1="8" x2="12" y2="12" />
                <line x1="12" y1="16" x2="12.01" y2="16" />
              </svg>
            </span>
            <span>{{ activeTab === 'math' ? '科研任务沙盒' : 'Docker 沙盒' }}{{ sandboxStatus?.ready ? '已就绪' : '未就绪' }}</span>
          </div>
          <div class="card-sub">
            {{ localPdfs.length ? `本地 PDF (${localPdfs.length})` : '暂无本地 PDF · 使用 arXiv 接口' }}
          </div>
          <div v-if="localPdfs.length" class="local-pdf-links">
            <a
              v-for="pdf in localPdfs"
              :key="pdf"
              class="local-pdf-link"
              :href="pdfHref(pdf)"
              target="_blank"
              rel="noopener noreferrer"
            >
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true">
                <path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
                <polyline points="15 3 21 3 21 9" />
                <line x1="10" y1="14" x2="21" y2="3" />
              </svg>
              <span>{{ fileName(pdf) }}</span>
            </a>
          </div>
        </div>
      </aside>

      <!-- Main Workspace -->
      <div class="main-pane">
        <header class="top-bar">
          <div>
            <h1 class="page-title">{{ tabTitle }}</h1>
            <div v-if="activeTab === 'math'" class="top-meta">在独立 Docker 沙盒内检查形式证明</div>
            <div v-else class="top-meta">
              <span>任务: {{ state?.task_id ?? 'IDLE' }}</span>
              <span>·</span>
              <span>
                {{
                  statusData?.ledger_valid === false
                    ? '账本哈希链异常'
                    : `SHA-256 账本正常 (${traceLedger.length} 条)`
                }}
              </span>
            </div>
          </div>

          <div class="top-actions">
            <button
              v-if="activeTab !== 'math'"
              type="button"
              class="lg-btn-clear lg-rim has-ico"
              @pointermove="onPointerGlow"
              @click="refreshSandbox"
            >
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <polyline points="23 4 23 10 17 10" />
                <path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10" />
              </svg>
              <span>刷新环境</span>
            </button>

            <button
              type="button"
              class="lg-btn-clear lg-rim lg-btn-icon"
              aria-label="排版与显示设置"
              @pointermove="onPointerGlow"
              @click="settingsOpen = !settingsOpen"
            >
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <circle cx="12" cy="12" r="3" />
                <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.09a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.09a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
              </svg>
            </button>

            <!-- Z2 Quiet Settings Popover -->
            <div v-if="settingsOpen" class="settings-popover" role="dialog" aria-label="显示与排版设置">
              <div class="setting-row">
                <span>字体大小</span>
                <select v-model="fontSize" class="setting-select" @change="applyAppearance">
                  <option value="14px">小 (14px)</option>
                  <option value="14.5px">标准 (14.5px)</option>
                  <option value="16px">中 (16px)</option>
                  <option value="18px">大 (18px)</option>
                </select>
              </div>
              <div class="setting-row">
                <span>正文行距</span>
                <select v-model="lineHeight" class="setting-select" @change="applyAppearance">
                  <option value="1.45">紧凑 (1.45)</option>
                  <option value="1.6">标准 (1.6)</option>
                  <option value="1.85">宽松 (1.85)</option>
                </select>
              </div>
              <div class="setting-row">
                <span>文字字距</span>
                <select v-model="letterSpacing" class="setting-select" @change="applyAppearance">
                  <option value="0em">默认 (0)</option>
                  <option value="0.01em">标准 (0.01em)</option>
                  <option value="0.04em">宽松 (0.04em)</option>
                </select>
              </div>
              <label class="setting-row">
                <span>降低透明度</span>
                <input v-model="reduceTransparency" type="checkbox" @change="applyAppearance" />
              </label>
              <div class="setting-row">
                <span class="card-sub">自动保存至本地浏览器</span>
                <button type="button" class="setting-select" @click="resetAppearance">恢复默认</button>
              </div>
            </div>
          </div>
        </header>

        <main class="content-scroll">
          <!-- Mandatory Docker Sandbox Preflight Gate -->
          <section v-if="activeTab !== 'math' && sandboxStatus && !sandboxStatus.ready" class="gate-card" aria-label="沙盒前置门禁">
            <div class="card-title-row">
              <span class="card-ico" style="color: var(--amber)" aria-hidden="true">
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
                  <line x1="12" y1="8" x2="12" y2="12" />
                  <line x1="12" y1="16" x2="12.01" y2="16" />
                </svg>
              </span>
              <div>
                <div class="card-title">
                  {{
                    sandboxStatus.docker_available
                      ? (isPreparing ? 'Docker 已启动，正在构建新版沙盒镜像...' : 'Docker 已启动，需构建新版沙盒镜像')
                      : '必须先启动 Docker 沙盒环境才可使用'
                  }}
                </div>
                <div class="card-sub">
                  {{
                    isPreparing
                      ? `正在拉取/安装依赖并构建 ${sandboxStatus.docker_image}，首次构建通常需要 1–3 分钟，请稍候...`
                      : sandboxStatus.message
                  }}
                </div>
              </div>
            </div>
            <div class="top-actions">
              <button
                v-if="sandboxStatus.docker_available"
                type="button"
                class="lg-btn-accent lg-rim has-ico"
                :disabled="isPreparing"
                @pointermove="onPointerGlow"
                @click="prepareSandbox"
              >
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z" />
                </svg>
                <span>{{ isPreparing ? '正在构建...' : '构建沙盒镜像' }}</span>
              </button>
              <button
                type="button"
                class="lg-btn-clear lg-rim has-ico"
                @pointermove="onPointerGlow"
                @click="refreshSandbox"
              >
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <polyline points="23 4 23 10 17 10" />
                  <path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10" />
                </svg>
                <span>检查沙盒</span>
              </button>
            </div>
          </section>

          <!-- Human-in-Loop Approval Banner -->
          <section v-if="activeTab !== 'math' && statusData?.paused_reason" class="approval-card" aria-label="人工审批门控">
            <div class="card-title-row">
              <span class="card-ico" style="color: var(--emerald)" aria-hidden="true">
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                  <circle cx="12" cy="12" r="9" />
                  <polyline points="9 12 11 14 15 10" />
                </svg>
              </span>
              <div>
                <div class="card-title">人工审批门控</div>
                <div class="card-sub">{{ statusData.paused_reason }}</div>
              </div>
            </div>
            <button
              type="button"
              class="lg-btn-emerald lg-rim has-ico"
              @pointermove="onPointerGlow"
              @click="approveTask"
            >
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <polyline points="20 6 9 17 4 12" />
              </svg>
              <span>批准并继续</span>
            </button>
          </section>

          <!-- Fluid Tab Stack -->
          <Transition name="fluid-pane" mode="out-in">
            <div :key="activeTab" class="pane-stack">
              <MathPanel v-if="activeTab === 'math'" />
              <!-- Z1.5 Hero Prompt & Progress Lens (Shown on Overview) -->
              <section v-if="activeTab === 'overview'" class="lens-hero" aria-label="研究课题启动">
            <div class="hero-grid">
              <div>
                <div class="card-sub">当前完成子任务</div>
                <div class="h-num-row">
                  <span class="h-num">{{ doneCount }}</span>
                  <span class="h-unit">/ {{ state?.plan.length ?? 0 }} 步</span>
                </div>
              </div>

              <div class="prompt-box">
                <div class="prompt-row">
                  <input
                    v-model="promptInput"
                    type="text"
                    class="prompt-input"
                    aria-label="研究课题 Prompt"
                    placeholder="输入研究课题 Prompt（支持 arXiv 检索与本地 papers/ PDF）..."
                    @keyup.enter="startResearch"
                  />
                  <button
                    type="button"
                    class="lg-btn-accent lg-rim has-ico"
                    :disabled="!sandboxStatus?.ready"
                    @pointermove="onPointerGlow"
                    @click="startResearch"
                  >
                    <svg class="play-tri" width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                      <polygon points="6 4 20 12 6 20 6 4" />
                    </svg>
                    <span>启动研究</span>
                  </button>
                </div>
                <p v-if="startError" class="error-banner">{{ startError }}</p>
              </div>
            </div>
          </section>

          <!-- Overview: Budget & Planner Flow -->
          <template v-if="activeTab === 'overview'">
            <section class="card" aria-label="资源预算监控">
              <div class="card-head">
                <h2 class="card-title card-title-row">
                  <span class="card-ico" aria-hidden="true">
                    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                      <path d="M12 2v4" />
                      <path d="M16.24 7.76l2.83-2.83" />
                      <circle cx="12" cy="14" r="7" />
                      <path d="M12 14l3-3" />
                    </svg>
                  </span>
                  <span>资源预算监控</span>
                </h2>
                <span class="card-sub">防止小参数模型超步或死循环</span>
              </div>
              <div class="budget-grid">
                <div class="stat-tile">
                  <span class="card-sub">编排步数</span>
                  <div class="stat-val-row">
                    <span class="stat-val">{{ state?.budget.current_step ?? 0 }}</span>
                    <span class="stat-max">/ {{ state?.budget.max_steps ?? 20 }}</span>
                  </div>
                  <div class="progress-track">
                    <div
                      class="progress-fill"
                      :style="{ width: pct(state?.budget.current_step ?? 0, state?.budget.max_steps ?? 20) }"
                    ></div>
                  </div>
                </div>

                <div class="stat-tile">
                  <span class="card-sub">Token 消耗</span>
                  <div class="stat-val-row">
                    <span class="stat-val">{{ state?.budget.used_tokens ?? 0 }}</span>
                    <span class="stat-max">/ {{ state?.budget.max_tokens ?? 100000 }}</span>
                  </div>
                  <div class="progress-track">
                    <div
                      class="progress-fill"
                      :style="{ width: pct(state?.budget.used_tokens ?? 0, state?.budget.max_tokens ?? 100000) }"
                    ></div>
                  </div>
                </div>

                <div class="stat-tile">
                  <span class="card-sub">沙盒耗时 (秒)</span>
                  <div class="stat-val-row">
                    <span class="stat-val">{{ state?.budget.used_docker_secs ?? 0 }}</span>
                    <span class="stat-max">/ {{ state?.budget.max_docker_secs ?? 600 }}</span>
                  </div>
                  <div class="progress-track">
                    <div
                      class="progress-fill"
                      :style="{ width: pct(state?.budget.used_docker_secs ?? 0, state?.budget.max_docker_secs ?? 600) }"
                    ></div>
                  </div>
                </div>
              </div>
            </section>

            <section class="card" aria-label="任务执行流">
              <div class="card-head">
                <h2 class="card-title card-title-row">
                  <span class="card-ico" aria-hidden="true">
                    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                      <polyline points="9 11 12 14 22 4" />
                      <path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11" />
                    </svg>
                  </span>
                  <span>任务执行流</span>
                </h2>
                <span class="card-sub">Planner 拆解与状态跃迁</span>
              </div>

              <div v-if="state?.plan.length" class="task-list">
                <div v-for="task in state.plan" :key="task.id" class="task-row">
                  <div class="slot-ico" aria-hidden="true">
                    <svg v-if="task.status.state === 'done'" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="var(--emerald)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                      <circle cx="12" cy="12" r="9" />
                      <polyline points="8.5 12.5 11 15 15.5 9.5" />
                    </svg>
                    <svg v-else width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="var(--ink-3)" stroke-width="1.8">
                      <circle cx="12" cy="12" r="9" />
                    </svg>
                  </div>
                  <div class="task-body">
                    <div class="task-head-line">
                      <span class="task-title" :class="{ 'is-done': task.status.state === 'done' }">
                        [{{ task.id }}] {{ workerLabel(task.worker) }}
                      </span>
                      <span class="pill-tag" :class="statusPillClass(task)">{{ statusText(task) }}</span>
                    </div>
                    <p class="task-desc">{{ task.description }}</p>
                  </div>
                </div>
              </div>
              <div v-else class="card-sub">尚未启动任务，请在上方输入研究课题。</div>
            </section>
          </template>

          <!-- Papers View -->
          <section v-if="activeTab === 'papers' || activeTab === 'overview'" class="card" aria-label="捕获文献证据">
            <div class="card-head">
              <h2 class="card-title card-title-row">
                <span class="card-ico" aria-hidden="true">
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20" />
                    <path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z" />
                  </svg>
                </span>
                <span>文献证据卡片</span>
              </h2>
              <span class="card-sub">{{ paperCards.length }} 篇</span>
            </div>

            <div v-if="paperCards.length" class="paper-list">
              <article v-for="(card, idx) in paperCards" :key="idx" class="paper-item">
                <div>
                  <a
                    v-if="safeHref(card.url) || safeHref(card.pdf_url)"
                    class="paper-title-link"
                    :href="safeHref(card.url) || safeHref(card.pdf_url)"
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    {{ card.title || 'Untitled' }}
                  </a>
                  <span v-else class="paper-title-link">{{ card.title || 'Untitled' }}</span>
                </div>

                <div class="paper-meta">
                  <span>{{ card.year ?? 'N/A' }}</span>
                  <span>·</span>
                  <span>{{ card.source }}</span>
                  <template v-if="safeHref(card.url)">
                    <span>·</span>
                    <a class="paper-action" :href="safeHref(card.url)" target="_blank" rel="noopener noreferrer">
                      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                        <path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
                        <polyline points="15 3 21 3 21 9" />
                        <line x1="10" y1="14" x2="21" y2="3" />
                      </svg>
                      <span>原文链接</span>
                    </a>
                  </template>
                  <template v-if="safeHref(card.pdf_url) && safeHref(card.pdf_url) !== safeHref(card.url)">
                    <span>·</span>
                    <a class="paper-action" :href="safeHref(card.pdf_url)" target="_blank" rel="noopener noreferrer">
                      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                        <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
                        <path d="M14 2v6h6" />
                      </svg>
                      <span>PDF 全文</span>
                    </a>
                  </template>
                </div>

                <p v-if="card.summary" class="paper-summary">{{ card.summary }}</p>
              </article>
            </div>
            <div v-else class="card-sub">等待 WelkinCatch 从本地 papers/ 或 arXiv 接口捕获文献...</div>
          </section>

          <!-- Sandbox Artifacts View -->
          <section v-if="activeTab === 'artifacts' || activeTab === 'overview'" class="card" aria-label="实验产物">
            <div class="card-head">
              <h2 class="card-title card-title-row">
                <span class="card-ico" aria-hidden="true">
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M3 3v18h18" />
                    <path d="M7 15l4-4 4 3 5-6" />
                  </svg>
                </span>
                <span>论文摘取图像与元数据</span>
              </h2>
              <span class="card-sub">{{ artifacts.length }} 个文件</span>
            </div>

            <div v-if="pngArtifacts.length" class="figure-gallery">
              <div v-for="fig in pngArtifacts" :key="fig.path" class="figure-card">
                <a :href="fig.url" target="_blank" rel="noopener noreferrer">
                  <img :src="`${fig.url}?t=${chartVersion}`" :alt="fig.meta?.paper_title || fig.name" />
                </a>
                <div class="figure-caption">
                  <strong v-if="fig.meta?.paper_title">{{ fig.meta.paper_title }}</strong>
                  <span v-else>{{ fig.name }}</span>
                  <span v-if="fig.meta?.page"> · 第 {{ fig.meta.page }} 页</span>
                  <div v-if="fig.meta?.caption">{{ fig.meta.caption }}</div>
                </div>
              </div>
            </div>

            <div v-if="artifacts.length" class="paper-meta" style="margin-top: 12px">
              <a
                v-for="item in artifacts"
                :key="item"
                class="paper-action"
                :href="artifactHref(item)"
                target="_blank"
                rel="noopener noreferrer"
              >
                <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
                  <polyline points="7 10 12 15 17 10" />
                  <line x1="12" y1="15" x2="12" y2="3" />
                </svg>
                <span>{{ fileName(item) }}</span>
              </a>
            </div>
            <div v-else class="card-sub">运行至 Docker 沙盒阶段后自动从论文 PDF 中摘取真实图像...</div>
          </section>

          <!-- Report & Trace Ledger View -->
          <div v-if="activeTab === 'report' || activeTab === 'overview'" class="grid-2">
            <section class="card" aria-label="LaTeX 报告预览">
              <div class="card-head">
                <h2 class="card-title card-title-row">
                  <span class="card-ico" aria-hidden="true">
                    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
                      <path d="M14 2v6h6" />
                      <line x1="8" y1="13" x2="16" y2="13" />
                      <line x1="8" y1="17" x2="13" y2="17" />
                    </svg>
                  </span>
                  <span>科研报告源码 (report.tex)</span>
                </h2>
                <button
                  type="button"
                  class="lg-btn-clear lg-rim has-ico"
                  :disabled="!statusData?.latex_report"
                  @pointermove="onPointerGlow"
                  @click="copyLatex"
                >
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                    <rect x="9" y="9" width="13" height="13" rx="2" ry="2" />
                    <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
                  </svg>
                  <span>{{ copyLabel }}</span>
                </button>
              </div>
              <pre class="code-block">{{ statusData?.latex_report || '等待全部步骤完成后自动生成...' }}</pre>
            </section>

            <section class="card" aria-label="Trace 账本">
              <div class="card-head">
                <h2 class="card-title card-title-row">
                  <span class="card-ico" aria-hidden="true">
                    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                      <rect x="3" y="11" width="18" height="11" rx="2" ry="2" />
                      <path d="M7 11V7a5 5 0 0 1 10 0v4" />
                    </svg>
                  </span>
                  <span>防篡改 Trace 账本</span>
                </h2>
                <span class="card-sub">{{ traceLedger.length }} 条</span>
              </div>
              <div v-if="reversedTrace.length" class="trace-list">
                <div v-for="entry in reversedTrace" :key="entry.seq" class="task-row">
                  <div class="task-body">
                    <div class="task-head-line">
                      <span class="pill-tag">#{{ entry.seq }} {{ entry.event_type }}</span>
                      <span class="card-sub">{{ entry.hash.slice(0, 12) }}...</span>
                    </div>
                    <pre class="code-block">{{ JSON.stringify(entry.payload).slice(0, 160) }}</pre>
                  </div>
                </div>
              </div>
              <div v-else class="card-sub">等待状态跃迁事件写入...</div>
            </section>
          </div>
            </div>
          </Transition>
        </main>
      </div>
    </div>
  </div>
</template>
