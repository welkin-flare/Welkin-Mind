export type WorkerType = 'literature_engine' | 'docker_sandbox'

export interface TaskStatus {
  state: 'pending' | 'awaiting_approval' | 'approved' | 'running' | 'verifying' | 'done' | 'failed'
  reason?: string
  error?: string
}

export interface SubTask {
  id: string
  description: string
  worker: WorkerType
  status: TaskStatus
  retry_count: number
  output_summary?: string | null
}

export interface Budget {
  max_tokens: number
  used_tokens: number
  max_docker_secs: number
  used_docker_secs: number
  max_steps: number
  current_step: number
}

export interface TraceEntry {
  seq: number
  timestamp: number
  event_type: string
  payload: unknown
  prev_hash: string
  hash: string
}

export interface PaperCard {
  title: string
  authors?: string[]
  year?: number | null
  doi?: string | null
  url?: string | null
  pdf_url?: string | null
  source: string
  summary?: string | null
  bibtex: string
}

export interface ResearchState {
  task_id: string
  prompt: string
  local_pdfs: string[]
  plan: SubTask[]
  paper_cards: PaperCard[]
  artifacts: string[]
  budget: Budget
  trace_ledger: TraceEntry[]
}

export interface SandboxDiagnostics {
  mode: string
  ready: boolean
  docker_available: boolean
  docker_detail: string
  docker_image: string
  docker_image_ready: boolean
  message: string
}

export interface StatusResp {
  state: ResearchState | null
  paused_reason: string | null
  latex_report: string | null
  ledger_valid: boolean
  sandbox_status: SandboxDiagnostics | null
  local_pdfs: string[]
}
export interface MathSkill {
  id: string
  title: string
  version: string
  instructions: string
  goal: string
  proof: string
}

export interface ProofResult {
  verified: boolean
  diagnostics: string
}
