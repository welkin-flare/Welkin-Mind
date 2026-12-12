<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import type { MathSkill, ProofResult } from './types'

const draftKey = 'welkin_math_draft_v1'
const goal = ref('(1 : Nat) + 1 = 2')
const proof = ref('rfl')
const skillId = ref('')
const skills = ref<MathSkill[]>([])
const skill = computed(() => skills.value.find(item => item.id === skillId.value))
type Action = 'suggest' | 'verify' | 'auto'
const busy = ref<'' | Action>('')
const automatic = ref(false)
const result = ref<ProofResult | null>(null)
const error = ref('')
const catalogError = ref('')
const setupNeeded = ref(false)
const draftHint = ref('')

async function loadSkills() {
  catalogError.value = ''
  try {
    const res = await fetch('/api/skills')
    if (!res.ok) throw Error((await res.json()).error || '读取技能库失败')
    skills.value = await res.json()
    if (!skill.value) skillId.value = skills.value[0]?.id || ''
  } catch (e) {
    skills.value = []
    skillId.value = ''
    catalogError.value = e instanceof Error ? e.message : '无法读取技能库'
  }
}

onMounted(() => {
  try {
    const saved = JSON.parse(localStorage.getItem(draftKey) || 'null')
    if (saved && typeof saved.goal === 'string' && typeof saved.proof === 'string') {
      goal.value = saved.goal
      proof.value = saved.proof
      skillId.value = saved.skillId || ''
    }
  } catch { /* Private browsing may disable storage. */ }
  loadSkills()
})

watch([goal, proof, skillId], () => {
  result.value = null
  error.value = ''
  setupNeeded.value = false
  draftHint.value = ''
  try { localStorage.setItem(draftKey, JSON.stringify({ goal: goal.value, proof: proof.value, skillId: skillId.value })) } catch { /* Draft stays in memory. */ }
}, { flush: 'sync' })

function loadExample() {
  if (!skill.value) return
  goal.value = skill.value.goal
  proof.value = skill.value.proof
}

async function submit(action: Action) {
  if (busy.value) return
  busy.value = action
  error.value = ''
  result.value = null
  draftHint.value = ''
  setupNeeded.value = false
  try {
    const res = await fetch('/api/math/' + (action === 'suggest' ? 'suggest' : 'verify'), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(action === 'suggest'
        ? { goal: goal.value, skill_id: skillId.value || null }
        : { goal: goal.value, proof: action === 'auto' ? 'grind' : proof.value }),
    })
    const data = await res.json()
    if (!res.ok) {
      setupNeeded.value = action !== 'suggest' && res.status === 503
      throw Error(data.error || '请求失败，请重试')
    }
    if (action !== 'suggest') {
      automatic.value = action === 'auto'
      if (automatic.value && data.verified) proof.value = 'grind'
      result.value = data
    } else {
      proof.value = data.proof
      draftHint.value = '已生成草稿，请核对步骤并运行 Lean。'
    }
  } catch (e) {
    error.value = e instanceof Error ? e.message : '无法连接工作台服务'
  } finally {
    busy.value = ''
  }
}
</script>

<template>
  <div class="math-panel">
    <section class="card">
      <div class="card-head"><h2 class="card-title">命题与证明</h2><span class="card-sub">Lean 4.24 · Std</span></div>
      <form @submit.prevent="submit('verify')">
        <label for="lean-goal">命题</label>
        <input id="lean-goal" v-model="goal" class="math-input" spellcheck="false" autocomplete="off" :disabled="!!busy" />
        <label for="lean-proof">证明步骤 <span class="card-sub">by</span></label>
        <textarea id="lean-proof" v-model="proof" class="math-input" rows="5" spellcheck="false" :disabled="!!busy" />
        <details class="card-sub">
          <summary>支持的命题与策略</summary>
          <p>变量用单个英文字母。可使用 Nat、Int、Prop、量词、逻辑连接词及常用算术运算。每行写一个策略，无需填写 theorem 或 by。</p>
          <code>rfl · decide · omega · grind · simp · simp_all · assumption · trivial · constructor · left · right · intro h · exact h</code>
        </details>
        <div class="math-actions">
          <button type="submit" class="lg-btn-accent lg-rim" :disabled="!!busy || !goal.trim() || !proof.trim()">{{ busy === 'verify' ? 'Lean 检查中…' : '运行 Lean 验证' }}</button>
          <button type="button" class="lg-btn-clear lg-rim" :disabled="!!busy || !goal.trim()" @click="submit('auto')">{{ busy === 'auto' ? 'Lean 搜索中…' : '自动证明' }}</button>
          <button type="button" class="lg-btn-clear lg-rim" :disabled="!!busy || !goal.trim()" @click="submit('suggest')">{{ busy === 'suggest' ? '正在生成…' : '用智能体起草证明' }}</button>
        </div>
      </form>
      <div class="math-output" role="status" aria-live="polite">
        <template v-if="result">
          <strong :class="result.verified ? 'math-success' : 'math-failure'">{{ result.verified ? 'Lean 验证通过' : automatic ? 'grind 未找到证明' : 'Lean 未接受此证明' }}</strong>
          <pre v-if="result.diagnostics" class="code-block">{{ result.diagnostics }}</pre>
        </template>
        <template v-else-if="error"><strong class="math-failure">请求未完成</strong><pre class="code-block">{{ error }}</pre></template>
        <span v-else class="card-sub">{{ draftHint || '等待验证' }}</span>
        <p v-if="setupNeeded" class="card-sub">启动 Docker 后，在仓库根目录构建 Lean 镜像，再运行验证。</p>
        <code v-if="setupNeeded">python scripts/setup-lean.py</code>
      </div>
    </section>
    <section class="card">
      <div class="card-head"><h2 class="card-title">证明技能库</h2><button type="button" class="lg-btn-clear lg-rim" :disabled="!!busy" @click="loadSkills">刷新技能</button></div>
      <p v-if="catalogError" role="alert">{{ catalogError }}</p>
      <p v-else-if="!skills.length" class="card-sub">暂无可用技能</p>
      <template v-else>
        <label for="lean-skill">智能体使用的技能</label>
        <div class="math-actions">
          <select id="lean-skill" v-model="skillId" class="setting-select" :disabled="!!busy">
            <option v-for="item in skills" :key="item.id" :value="item.id">{{ item.title }} · v{{ item.version }}</option>
          </select>
          <button type="button" class="lg-btn-clear lg-rim" :disabled="!!busy" @click="loadExample">载入示例</button>
        </div>
        <p class="card-sub">{{ skill?.instructions }}</p>
      </template>
    </section>
  </div>
</template>

<style scoped>
.math-panel { display: grid; min-width: 0; gap: var(--sp-4); }
.math-panel label { display: block; margin-bottom: var(--sp-2); font-weight: 600; }
.math-panel label span { font-family: var(--font-mono); margin-left: var(--sp-1); }
.math-input { display: block; box-sizing: border-box; width: 100%; margin-bottom: var(--sp-4); padding: var(--sp-3) var(--sp-4); border: 1px solid var(--divider); border-radius: var(--sp-3); background: var(--inner-tint); color: var(--ink-1); font: inherit; font-family: var(--font-mono); letter-spacing: inherit; }
textarea.math-input { resize: vertical; min-height: 6em; }
.math-panel :focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
.math-actions { display: flex; flex-wrap: wrap; align-items: center; gap: var(--sp-2); margin-top: var(--sp-3); }
.math-panel summary { cursor: pointer; }
.math-output { margin-top: var(--sp-4); border-top: 1px solid var(--divider); padding-top: var(--sp-3); overflow-wrap: anywhere; }
.math-output pre { white-space: pre-wrap; }
.math-success { color: var(--emerald); }
.math-failure { color: var(--danger); }
@media (max-width: 960px) { .math-input { font-size: max(16px, var(--user-font-size)); } }
</style>
