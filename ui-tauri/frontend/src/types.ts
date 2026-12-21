export type Mode = 'dry-run' | 'background' | 'drive';
export type ApprovalPolicy = 'always' | 'high_risk' | 'never';

export interface ModelConfig {
  provider: string;
  base_url: string;
  api_key: string;
  model: string;
  temperature: number;
  send_image: boolean;
  max_steps: number;
  adaptive_steps?: boolean;
}

export interface SafetyConfig {
  allow_drive: boolean;
  approval_policy: ApprovalPolicy;
  blocked_apps: string[];
  high_risk_keywords: string[];
  step_delay_ms: number;
  approval_timeout_secs: number;
}

export interface PerceptionConfig {
  max_width: number;
  include_uia: boolean;
  include_ocr: boolean;
  draw_som: boolean;
  text_first_compression?: boolean;
  app_notes: Record<string, string>;
}

export interface UiConfig {
  auto_hide_on_drive: boolean;
  show_overlay_on_run: boolean;
  default_mode: Mode;
}

export interface HarnessConfig {
  model: ModelConfig;
  safety: SafetyConfig;
  perception: PerceptionConfig;
  ui: UiConfig;
}

export interface SafetyStatus {
  emergency_stopped: boolean;
  user_input_count: number;
  hooks_alive: boolean;
  foreground_elevated: boolean;
}

export interface DisplayInfo {
  id: number;
  left: number;
  top: number;
  width: number;
  height: number;
  primary: boolean;
}

export interface WindowInfo {
  hwnd: number;
  pid: number;
  start_time: number;
  title: string;
  process_name: string;
  class_name: string;
  rect: [number, number, number, number];
  elevated: boolean;
}

export interface UiElement {
  id: number;
  control_type: string;
  name: string;
  automation_id: string;
  value?: string | null;
  enabled: boolean;
  rect: [number, number, number, number];
  screen_rect: [number, number, number, number];
}

export interface OcrLine {
  text: string;
  rect: [number, number, number, number];
}

export interface ObserveDto {
  width: number;
  height: number;
  region: [number, number, number, number];
  frame_id: number;
  changed: boolean;
  foreground_elevated: boolean;
  elements: UiElement[];
  ocr_lines: OcrLine[];
  elapsed_ms: number;
  jpeg_base64: string;
}

export interface ActResult {
  ok: boolean;
  via: string;
  message: string;
}

export interface IntentPlan {
  goal: string;
  route: string;
  deliverable: string;
  search_queries?: string[];
  open_browser_url?: string | null;
  browser?: string | null;
  cli_commands?: string[];
  target_app?: string | null;
  attention_hints?: string[];
  sub_steps?: string[];
}

export interface StepRecord {
  step: number;
  observe_ms: number;
  llm_ms: number;
  act_ms: number;
  thought: string;
  reply: string;
  risk_level: 'low' | 'medium' | 'high' | string;
  risk_reason: string;
  approved: boolean | null;
  compression_pct?: number | null;
  tier1_count?: number | null;
  actions: Record<string, unknown>[];
  results: string[];
}

export interface RunRecord {
  id: string;
  task: string;
  started_at: number;
  finished_at?: number | null;
  status: 'running' | 'done' | 'stopped' | 'error' | string;
  summary: string;
  final_answer?: string | null;
  report_path?: string | null;
  report_url?: string | null;
  intent_plan?: IntentPlan | null;
  mode: Mode;
  provider: string;
  model: string;
  target?: string | null;
  steps: StepRecord[];
}

export interface ApprovalRequest {
  id: string;
  step: number;
  risk_level: string;
  risk_reason: string;
  thought: string;
  actions: Record<string, unknown>[];
  jpeg_base64: string;
  timeout_secs: number;
}

export interface PingResult {
  ok: boolean;
  latency_ms: number;
  reply: string;
  error?: string | null;
}

export interface DoctorReport {
  hooks_alive: boolean;
  emergency_stopped: boolean;
  foreground_elevated: boolean;
  displays: DisplayInfo[];
  window_count: number;
  config_path: string;
  model_configured: boolean;
  allow_drive: boolean;
}

export interface VisionModelStatus {
  models_dir: string;
  icon_detect_ready: boolean;
  ocr_det_ready: boolean;
  ocr_rec_ready: boolean;
  dict_ready: boolean;
  ready_all: boolean;
  provider: string;
  total_mb: number;
}

export interface ProviderPreset {
  id: string;
  label: string;
  desc: string;
  base_url: string;
  model: string;
  send_image: boolean;
  needs_key: boolean;
}

export const PROVIDER_PRESETS: ProviderPreset[] = [
  {
    id: 'openai',
    label: 'OpenAI',
    desc: 'GPT-4o / GPT-4o-mini（视觉+UIA）',
    base_url: 'https://api.openai.com/v1',
    model: 'gpt-4o-mini',
    send_image: true,
    needs_key: true,
  },
  {
    id: 'gemini',
    label: 'Google Gemini',
    desc: 'Gemini 2.5 Flash（视觉+UIA）',
    base_url: 'https://generativelanguage.googleapis.com/v1beta/openai',
    model: 'gemini-2.5-flash',
    send_image: true,
    needs_key: true,
  },
  {
    id: 'deepseek',
    label: 'DeepSeek',
    desc: 'DeepSeek Chat（纯 UIA + WinRT OCR）',
    base_url: 'https://api.deepseek.com/v1',
    model: 'deepseek-chat',
    send_image: false,
    needs_key: true,
  },
  {
    id: 'openrouter',
    label: 'OpenRouter',
    desc: 'Claude / GPT / Gemini 统一路由',
    base_url: 'https://openrouter.ai/api/v1',
    model: 'anthropic/claude-3.5-sonnet',
    send_image: true,
    needs_key: true,
  },
  {
    id: 'ollama',
    label: 'Ollama (本地)',
    desc: '本机私有模型，免 API Key',
    base_url: 'http://127.0.0.1:11434/v1',
    model: 'qwen2.5vl:7b',
    send_image: true,
    needs_key: false,
  },
  {
    id: 'custom',
    label: '自定义兼容接口',
    desc: 'LM Studio / vLLM / 企业网关',
    base_url: 'http://127.0.0.1:8000/v1',
    model: 'custom-model',
    send_image: true,
    needs_key: false,
  },
];
