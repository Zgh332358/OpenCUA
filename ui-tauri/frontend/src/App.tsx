import React, { useEffect, useId, useRef, useState } from 'react';
import {
  Badge,
  Body1,
  Button,
  Caption1,
  Card,
  Divider,
  Dropdown,
  FluentProvider,
  Input,
  MessageBar,
  MessageBarBody,
  Option,
  Spinner,
  Subtitle1,
  Subtitle2,
  Tab,
  TabList,
  Textarea,
  Toast,
  ToastBody,
  Toaster,
  ToastTitle,
  Tooltip,
  makeStyles,
  tokens,
  useToastController,
  webDarkTheme,
  webLightTheme,
} from '@fluentui/react-components';
import {
  ArrowClockwise20Regular,
  Camera20Regular,
  Delete20Regular,
  Desktop20Regular,
  DocumentText20Regular,
  History20Regular,
  Home20Regular,
  Layer20Regular,
  Pause20Regular,
  Play20Filled,
  Send20Regular,
  Settings20Regular,
  ShieldCheckmark20Regular,
  ShieldError20Filled,
  SlideSearch20Regular,
  Stop20Filled,
  WeatherMoon20Regular,
  WeatherSunny20Regular,
  Window20Regular,
} from '@fluentui/react-icons';
import { invoke, listen } from './tauri';
import {
  ActResult,
  ApprovalRequest,
  HarnessConfig,
  IntentPlan,
  Mode,
  ObserveDto,
  RunRecord,
  SafetyStatus,
  StepRecord,
  WindowInfo,
} from './types';
import { SettingsView } from './components/SettingsView';
import { ApprovalModal } from './components/ApprovalModal';
import { StepTimeline } from './components/StepTimeline';
import { InspectorDrawer } from './components/InspectorDrawer';
import { DeliverableViewer } from './components/DeliverableViewer';

type NavPage = 'workspace' | 'history' | 'settings';

const DEFAULT_CONFIG: HarnessConfig = {
  model: {
    provider: 'openai',
    base_url: 'https://api.openai.com/v1',
    api_key: '',
    model: 'gpt-4o-mini',
    temperature: 0.1,
    send_image: true,
    max_steps: 30,
    adaptive_steps: true,
  },
  safety: {
    allow_drive: true,
    approval_policy: 'high_risk',
    blocked_apps: ['1password', 'keepass', 'bitwarden'],
    high_risk_keywords: ['delete', 'pay', 'send', '删除', '支付', '发送'],
    step_delay_ms: 500,
    approval_timeout_secs: 120,
  },
  perception: {
    max_width: 1280,
    include_uia: true,
    include_ocr: true,
    draw_som: true,
    text_first_compression: true,
    app_notes: {},
  },
  ui: {
    auto_hide_on_drive: true,
    show_overlay_on_run: true,
    default_mode: 'drive',
  },
};

const useStyles = makeStyles({
  shell: {
    height: '100vh',
    width: '100vw',
    display: 'flex',
    overflow: 'hidden',
    backgroundColor: tokens.colorNeutralBackground2,
    color: tokens.colorNeutralForeground1,
  },
  sidebar: {
    width: '204px',
    flexShrink: 0,
    display: 'flex',
    flexDirection: 'column',
    justifyContent: 'space-between',
    padding: '14px 10px',
    backgroundColor: tokens.colorNeutralBackground3,
    borderRight: `1px solid ${tokens.colorNeutralStroke2}`,
  },
  brand: {
    display: 'flex',
    alignItems: 'center',
    gap: '10px',
    padding: '4px 8px 14px',
  },
  brandMark: {
    width: '30px',
    height: '30px',
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: tokens.colorBrandBackground,
    color: tokens.colorNeutralForegroundOnBrand,
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
  },
  navList: {
    display: 'flex',
    flexDirection: 'column',
    gap: '4px',
  },
  navBtn: {
    justifyContent: 'flex-start',
    width: '100%',
    paddingLeft: '10px',
    paddingRight: '10px',
    height: '36px',
  },
  navActive: {
    backgroundColor: tokens.colorNeutralBackground1,
    boxShadow: tokens.shadow2,
    fontWeight: 600,
  },
  mainCol: {
    flex: 1,
    minWidth: 0,
    display: 'flex',
    flexDirection: 'column',
    overflow: 'hidden',
  },
  topbar: {
    height: '52px',
    padding: '0 18px',
    backgroundColor: tokens.colorNeutralBackground1,
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: '12px',
    flexShrink: 0,
  },
  workspaceBody: {
    flex: 1,
    minHeight: 0,
    display: 'grid',
    gridTemplateColumns: 'minmax(360px, 1fr) minmax(430px, 470px)',
    gap: '14px',
    padding: '14px',
    overflow: 'hidden',
  },
  surfaceCard: {
    display: 'flex',
    flexDirection: 'column',
    minHeight: 0,
    overflow: 'hidden',
    padding: 0,
    backgroundColor: tokens.colorNeutralBackground1,
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    borderRadius: tokens.borderRadiusLarge,
    boxShadow: tokens.shadow4,
  },
  cardHeader: {
    padding: '10px 14px',
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: '8px',
    flexShrink: 0,
  },
  stage: {
    flex: 1,
    minHeight: 0,
    overflow: 'auto',
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
    padding: '16px',
    backgroundColor: tokens.colorNeutralBackground2,
  },
  historyGrid: {
    flex: 1,
    minHeight: 0,
    display: 'grid',
    gridTemplateColumns: '320px 1fr',
    overflow: 'hidden',
  },
});

function MainApp({ dark, onToggleTheme }: { dark: boolean; onToggleTheme: () => void }) {
  const styles = useStyles();
  const toasterId = useId();
  const { dispatchToast } = useToastController(toasterId);

  const [page, setPage] = useState<NavPage>('workspace');
  const [config, setConfig] = useState<HarnessConfig>(DEFAULT_CONFIG);
  const [mode, setMode] = useState<Mode>('drive');
  const [windows, setWindows] = useState<WindowInfo[]>([]);
  const [target, setTarget] = useState<string>('');
  const [status, setStatus] = useState<SafetyStatus>({
    emergency_stopped: false,
    user_input_count: 0,
    hooks_alive: false,
    foreground_elevated: false,
  });

  const [lastObs, setLastObs] = useState<ObserveDto | null>(null);
  const [observing, setObserving] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [inspectorTab, setInspectorTab] = useState<'uia' | 'ocr' | 'manual'>('uia');
  const [hoveredElId, setHoveredElId] = useState<number | null>(null);

  const [taskInput, setTaskInput] = useState('');
  const [steerInput, setSteerInput] = useState('');
  const [running, setRunning] = useState(false);
  const [paused, setPaused] = useState(false);
  const [steps, setSteps] = useState<StepRecord[]>([]);
  const [intentPlan, setIntentPlan] = useState<IntentPlan | null>(null);
  const [finalAnswer, setFinalAnswer] = useState<string | null>(null);
  const [reportPath, setReportPath] = useState<string | null>(null);
  const [reportUrl, setReportUrl] = useState<string | null>(null);
  const [stageTab, setStageTab] = useState<'screen' | 'document'>('screen');
  const [liveEvents, setLiveEvents] = useState<{ ts: string; kind: string; message: string }[]>([]);
  const [approvalReq, setApprovalReq] = useState<ApprovalRequest | null>(null);

  const [runs, setRuns] = useState<RunRecord[]>([]);
  const [selectedRun, setSelectedRun] = useState<RunRecord | null>(null);

  const imgRef = useRef<HTMLImageElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  function notify(title: string, body?: string, intent: 'success' | 'error' | 'info' = 'info') {
    dispatchToast(
      <Toast>
        <ToastTitle>{title}</ToastTitle>
        {body && <ToastBody>{body}</ToastBody>}
      </Toast>,
      { intent, timeout: 3200 }
    );
  }

  function pushEvent(kind: string, message: string) {
    const ts = new Date().toLocaleTimeString();
    setLiveEvents((prev) => [{ ts, kind, message }, ...prev].slice(0, 30));
  }

  async function refreshWindows() {
    try {
      const list = await invoke<WindowInfo[]>('list_windows');
      setWindows(list);
    } catch (e) {
      notify('枚举窗口失败', String(e), 'error');
    }
  }

  async function refreshStatus() {
    try {
      const s = await invoke<SafetyStatus>('get_status');
      setStatus(s);
    } catch (_) {}
  }

  async function refreshRuns() {
    try {
      const list = await invoke<RunRecord[]>('list_runs');
      setRuns(list);
    } catch (_) {}
  }

  useEffect(() => {
    (async () => {
      try {
        const cfg = await invoke<HarnessConfig>('get_config');
        setConfig(cfg);
        setMode(cfg.ui.default_mode || 'drive');
      } catch (_) {}
      refreshWindows();
      refreshStatus();
      refreshRuns();
    })();

    const timer = setInterval(refreshStatus, 1500);
    const unlisteners: (() => void)[] = [];

    listen<ObserveDto>('agent-frame', (obs) => setLastObs(obs)).then((u) => unlisteners.push(u));
    listen<IntentPlan>('agent-intent', (plan) => setIntentPlan(plan)).then((u) => unlisteners.push(u));
    listen<StepRecord>('agent-step', (rec) => setSteps((prev) => [...prev, rec])).then((u) => unlisteners.push(u));
    listen<{ kind: string; message: string }>('agent-event', (ev) => pushEvent(ev.kind, ev.message)).then((u) =>
      unlisteners.push(u)
    );
    listen<{ paused: boolean }>('agent-paused', (ev) => setPaused(ev.paused)).then((u) => unlisteners.push(u));
    listen<ApprovalRequest>('agent-approval-requested', (req) => setApprovalReq(req)).then((u) =>
      unlisteners.push(u)
    );
    listen<RunRecord>('agent-finished', (run) => {
      setRunning(false);
      setPaused(false);
      setApprovalReq(null);
      if (run.final_answer) {
        setFinalAnswer(run.final_answer);
        setReportPath(run.report_path ?? null);
        setReportUrl(run.report_url ?? null);
        setStageTab('document');
      }
      setRuns((prev) => [run, ...prev.filter((r) => r.id !== run.id)].slice(0, 30));
      const isDry = run.mode === 'dry-run';
      notify(
        run.status === 'done'
          ? isDry
            ? '演练完成（未实际执行）'
            : '任务已完成'
          : run.status === 'error'
          ? '任务出错'
          : '任务已停止',
        isDry ? '当前为 Dry-run 演练模式，请切换到「后台」或「接管」才会真正执行动作' : run.summary,
        run.status === 'done' ? (isDry ? 'info' : 'success') : run.status === 'error' ? 'error' : 'info'
      );
      refreshStatus();
    }).then((u) => unlisteners.push(u));

    return () => {
      clearInterval(timer);
      unlisteners.forEach((u) => u());
    };
  }, []);

  useEffect(() => {
    drawCanvas();
  }, [lastObs, inspectorOpen, inspectorTab, hoveredElId]);

  function drawCanvas() {
    const img = imgRef.current;
    const canvas = canvasRef.current;
    if (!img || !canvas || !lastObs || !img.clientWidth) return;
    canvas.width = img.clientWidth;
    canvas.height = img.clientHeight;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.clearRect(0, 0, canvas.width, canvas.height);

    if (!inspectorOpen && hoveredElId === null) return;
    const sx = canvas.width / lastObs.width;
    const sy = canvas.height / lastObs.height;

    if (inspectorTab === 'uia') {
      for (const e of lastObs.elements) {
        const [x, y, w, h] = e.rect;
        const hot = e.id === hoveredElId;
        ctx.strokeStyle = hot ? '#c42b1c' : 'rgba(15, 108, 189, 0.65)';
        ctx.lineWidth = hot ? 2.5 : 1;
        ctx.strokeRect(x * sx, y * sy, w * sx, h * sy);
        if (hot) {
          ctx.fillStyle = '#c42b1c';
          ctx.fillRect(x * sx, Math.max(0, y * sy - 18), 38, 18);
          ctx.fillStyle = '#fff';
          ctx.font = '11px Segoe UI, sans-serif';
          ctx.fillText(`#${e.id}`, x * sx + 5, Math.max(13, y * sy - 5));
        }
      }
    } else if (inspectorTab === 'ocr') {
      for (const l of lastObs.ocr_lines) {
        const [x, y, w, h] = l.rect;
        ctx.strokeStyle = 'rgba(16, 124, 16, 0.7)';
        ctx.lineWidth = 1;
        ctx.strokeRect(x * sx, y * sy, w * sx, h * sy);
      }
    }
  }

  async function doObserve() {
    setObserving(true);
    try {
      const obs = await invoke<ObserveDto>('observe', {
        opts: {
          display: 1,
          target: target || null,
          roi: null,
          include_uia: config.perception.include_uia,
          include_ocr: config.perception.include_ocr,
          draw_som: config.perception.draw_som,
          draw_grid: true,
          detect_icons: true,
          max_width: config.perception.max_width,
        },
      });
      setLastObs(obs);
      setStageTab('screen');
      notify(
        '采屏完成',
        `${obs.width}×${obs.height} · ${obs.elements.length} 个控件 · ${obs.ocr_lines.length} 行文字 (${obs.elapsed_ms}ms)`,
        'info'
      );
    } catch (e) {
      notify('采屏失败', String(e), 'error');
    } finally {
      setObserving(false);
    }
  }

  async function doManualAct(action: Record<string, unknown>) {
    try {
      const res = await invoke<ActResult>('act', { mode, action });
      notify(res.ok ? `已执行 [${res.via}]` : '执行未通过', res.message, res.ok ? 'success' : 'error');
      refreshStatus();
    } catch (e) {
      notify('执行异常', String(e), 'error');
    }
  }

  function handleImgClick(ev: React.MouseEvent<HTMLImageElement>) {
    if (!lastObs || !imgRef.current) return;
    const r = imgRef.current.getBoundingClientRect();
    const x = Math.round((ev.clientX - r.left) * (lastObs.width / r.width));
    const y = Math.round((ev.clientY - r.top) * (lastObs.height / r.height));
    doManualAct({ type: 'click', x, y, button: 'left', double: false });
  }

  async function handleStartAgent(overrideTask?: string) {
    const task = (overrideTask ?? taskInput).trim();
    if (!task) return;
    if (config.model.provider !== 'ollama' && !config.model.api_key.trim()) {
      notify('尚未配置 API Key', '请先在「设置 → 模型与连接」填写密钥或切换本地 Ollama', 'info');
      setPage('settings');
      return;
    }
    setSteps([]);
    setIntentPlan(null);
    setFinalAnswer(null);
    setReportPath(null);
    setReportUrl(null);
    setLiveEvents([]);
    setRunning(true);
    setPaused(false);
    setPage('workspace');
    try {
      await invoke('start_agent', {
        req: {
          task,
          mode,
          target: target || null,
          max_steps: config.model.max_steps,
          adaptive_steps: config.model.adaptive_steps ?? true,
        },
      });
    } catch (e) {
      setRunning(false);
      notify('无法启动任务', String(e), 'error');
    }
  }

  async function handleStopAgent() {
    await invoke('stop_agent');
    pushEvent('stopped', '已请求停止任务...');
  }

  async function handleTogglePause() {
    if (paused) {
      await invoke('resume_agent');
    } else {
      await invoke('pause_agent');
    }
  }

  async function handleSteer() {
    const note = steerInput.trim();
    if (!note) return;
    try {
      await invoke('steer_agent', { note });
      setSteerInput('');
      notify('已发送纠偏指令', '将在下一步推理时优先采纳', 'info');
    } catch (e) {
      notify('发送失败', String(e), 'error');
    }
  }

  async function handleResolveApproval(
    id: string,
    decision: 'approve_once' | 'approve_run' | 'reject' | 'abort',
    note?: string
  ) {
    setApprovalReq(null);
    try {
      await invoke('resolve_approval', { id, decision, note: note ?? null });
    } catch (e) {
      notify('审批回传失败', String(e), 'error');
    }
  }

  async function handleResetStop() {
    await invoke('reset_stop');
    notify('已解除全局急停', '现在可以继续执行任务', 'success');
    refreshStatus();
  }

  async function handleToggleOverlay() {
    try {
      const visible = await invoke<boolean>('toggle_overlay');
      notify('桌面状态条', visible ? '已显示在屏幕左上角（鼠标穿透）' : '已隐藏', 'info');
    } catch (_) {}
  }

  const targetDisplayName = target
    ? windows.find((w) => `pid:${w.pid}` === target)?.process_name || target
    : '全屏捕获（主显示器）';

  const modelReady =
    Boolean(config.model.base_url.trim() && config.model.model.trim()) &&
    (config.model.provider === 'ollama' || Boolean(config.model.api_key.trim()));

  return (
    <div className={styles.shell}>
      <Toaster toasterId={toasterId} position="top-end" />

      {/* Windows 11 Left Navigation Sidebar */}
      <aside className={styles.sidebar}>
        <div>
          <div className={styles.brand}>
            <div className={styles.brandMark}>
              <Desktop20Regular />
            </div>
            <div>
              <Body1 block style={{ fontWeight: 600, lineHeight: 1.2 }}>
                WinCUA
              </Body1>
              <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>桌面自动化工作台</Caption1>
            </div>
          </div>

          <div className={styles.navList}>
            <Button
              appearance="subtle"
              icon={<Home20Regular />}
              className={`${styles.navBtn} ${page === 'workspace' ? styles.navActive : ''}`}
              onClick={() => setPage('workspace')}
            >
              工作台
            </Button>
            <Button
              appearance="subtle"
              icon={<History20Regular />}
              className={`${styles.navBtn} ${page === 'history' ? styles.navActive : ''}`}
              onClick={() => {
                setPage('history');
                refreshRuns();
              }}
            >
              历史记录
            </Button>
            <Button
              appearance="subtle"
              icon={<Settings20Regular />}
              className={`${styles.navBtn} ${page === 'settings' ? styles.navActive : ''}`}
              onClick={() => setPage('settings')}
            >
              设置
              {!modelReady && (
                <Badge appearance="filled" color="warning" size="extra-small" style={{ marginLeft: 'auto' }} />
              )}
            </Button>
          </div>
        </div>

        {/* Bottom Controls + Safety Status */}
        <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
          <Divider style={{ marginBottom: 4 }} />
          <Button
            appearance="subtle"
            size="small"
            icon={<Layer20Regular />}
            className={styles.navBtn}
            onClick={handleToggleOverlay}
          >
            切换悬浮状态条
          </Button>
          <Button
            appearance="subtle"
            size="small"
            icon={dark ? <WeatherSunny20Regular /> : <WeatherMoon20Regular />}
            className={styles.navBtn}
            onClick={onToggleTheme}
          >
            {dark ? '切换浅色外观' : '切换深色外观'}
          </Button>

          {status.emergency_stopped ? (
            <Button
              appearance="primary"
              style={{ backgroundColor: tokens.colorPaletteRedBackground3, marginTop: 4 }}
              icon={<ShieldError20Filled />}
              onClick={handleResetStop}
            >
              解除 Esc×2 急停
            </Button>
          ) : (
            <Card appearance="subtle" style={{ padding: '8px 10px', marginTop: 4 }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                <ShieldCheckmark20Regular
                  style={{
                    color: status.hooks_alive
                      ? tokens.colorPaletteGreenForeground1
                      : tokens.colorNeutralForeground3,
                  }}
                />
                <Caption1 style={{ fontWeight: 500 }}>
                  {status.hooks_alive ? '安全钩子已启用' : '安全钩子离线'}
                </Caption1>
              </div>
              <Caption1 block style={{ color: tokens.colorNeutralForeground3, marginTop: 2 }}>
                随时连按两次 Esc 立即急停
              </Caption1>
            </Card>
          )}
        </div>
      </aside>

      {/* Main Content Area */}
      <div className={styles.mainCol}>
        {page === 'workspace' && (
          <>
            {/* Top Command Bar */}
            <header className={styles.topbar}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                <Dropdown
                  style={{ minWidth: 210, maxWidth: 260 }}
                  size="small"
                  value={targetDisplayName}
                  selectedOptions={[target]}
                  onOptionSelect={(_, d) => setTarget(d.optionValue || '')}
                >
                  <Option value="">全屏捕获（主显示器）</Option>
                  {windows.map((w) => (
                    <Option key={w.hwnd} value={`pid:${w.pid}`} text={`${w.process_name} — ${w.title}`}>
                      {w.process_name}
                      {w.elevated ? ' [管理员]' : ''} — {(w.title || w.class_name).slice(0, 26)}
                    </Option>
                  ))}
                </Dropdown>

                <Tooltip content="刷新窗口列表" relationship="label">
                  <Button
                    appearance="subtle"
                    size="small"
                    icon={<ArrowClockwise20Regular />}
                    onClick={refreshWindows}
                  />
                </Tooltip>

                <Divider vertical style={{ height: 20 }} />

                <TabList
                  size="small"
                  selectedValue={mode}
                  onTabSelect={(_, d) => {
                    const next = d.value as Mode;
                    if (next === 'drive' && !config.safety.allow_drive) {
                      notify('Drive 模式已锁定', '请先在「设置 → 安全与审批门」开启允许 Drive 模式', 'info');
                      return;
                    }
                    setMode(next);
                  }}
                >
                  <Tab value="dry-run">演练 (Dry-run)</Tab>
                  <Tab value="background">后台 (Background)</Tab>
                  <Tab value="drive" disabled={!config.safety.allow_drive}>
                    接管 (Drive)
                  </Tab>
                </TabList>
              </div>

              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <Button
                  appearance="subtle"
                  size="small"
                  icon={<Window20Regular />}
                  onClick={() => setPage('settings')}
                >
                  {config.model.model}
                  {!modelReady ? '（未配置）' : ''}
                </Button>
                <Button
                  appearance="secondary"
                  size="small"
                  icon={observing ? <Spinner size="tiny" /> : <Camera20Regular />}
                  disabled={observing}
                  onClick={doObserve}
                >
                  采屏
                </Button>
                <Button
                  appearance="subtle"
                  size="small"
                  icon={<SlideSearch20Regular />}
                  onClick={() => setInspectorOpen(true)}
                >
                  检查器
                </Button>
              </div>
            </header>

            {/* Split Workspace */}
            <div className={styles.workspaceBody}>
              {/* Left: Live Screen Preview & Deliverable Document Reader */}
              <div className={styles.surfaceCard}>
                <div className={styles.cardHeader}>
                  <TabList
                    size="small"
                    selectedValue={stageTab}
                    onTabSelect={(_, d) => setStageTab(d.value as 'screen' | 'document')}
                  >
                    <Tab value="screen" icon={<Camera20Regular />}>
                      实时画面
                    </Tab>
                    <Tab value="document" icon={<DocumentText20Regular />}>
                      交付文档
                      {finalAnswer && (
                        <Badge
                          appearance="filled"
                          color="success"
                          size="extra-small"
                          style={{ marginLeft: 6 }}
                        />
                      )}
                    </Tab>
                  </TabList>

                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                    {stageTab === 'screen' && lastObs && (
                      <Caption1
                        style={{
                          color: tokens.colorNeutralForeground3,
                          fontFamily: 'Consolas, monospace',
                          whiteSpace: 'nowrap',
                        }}
                      >
                        #{lastObs.frame_id} · {lastObs.width}×{lastObs.height} · UIA {lastObs.elements.length} · OCR{' '}
                        {lastObs.ocr_lines.length} · {lastObs.elapsed_ms}ms
                      </Caption1>
                    )}
                    {status.foreground_elevated && (
                      <Badge appearance="tint" color="warning" size="small" style={{ whiteSpace: 'nowrap' }}>
                        前台管理员窗口
                      </Badge>
                    )}
                  </div>
                </div>

                {stageTab === 'document' ? (
                  <div
                    style={{
                      flex: 1,
                      minHeight: 0,
                      overflowY: 'auto',
                      overflowX: 'hidden',
                      padding: '18px 20px',
                      backgroundColor: tokens.colorNeutralBackground2,
                    }}
                  >
                    {finalAnswer ? (
                      <div style={{ maxWidth: 840, margin: '0 auto' }}>
                        <DeliverableViewer
                          answer={finalAnswer}
                          task={taskInput || undefined}
                          intentGoal={intentPlan?.goal}
                          reportPath={reportPath}
                          reportUrl={reportUrl}
                          onNotify={notify}
                        />
                      </div>
                    ) : (
                      <div
                        style={{
                          height: '100%',
                          display: 'flex',
                          flexDirection: 'column',
                          alignItems: 'center',
                          justifyContent: 'center',
                          textAlign: 'center',
                          color: tokens.colorNeutralForeground3,
                          gap: 8,
                        }}
                      >
                        <DocumentText20Regular style={{ width: 36, height: 36, opacity: 0.6 }} />
                        <Body1 style={{ fontWeight: 500, color: tokens.colorNeutralForeground2 }}>
                          暂无交付文档
                        </Body1>
                        <Caption1 style={{ maxWidth: 300, lineHeight: 1.5 }}>
                          当右侧任务完成信息汇总或报告生成后，完整排版文档与可点击文件链接会自动展示在这里。
                        </Caption1>
                      </div>
                    )}
                  </div>
                ) : (
                  <div className={styles.stage}>
                    {lastObs ? (
                      <div style={{ position: 'relative', display: 'inline-block' }}>
                        <img
                          ref={imgRef}
                          src={`data:image/jpeg;base64,${lastObs.jpeg_base64}`}
                          alt="桌面实时截图"
                          onLoad={drawCanvas}
                          onClick={handleImgClick}
                          style={{
                            display: 'block',
                            maxWidth: '100%',
                            maxHeight: 'calc(100vh - 170px)',
                            borderRadius: tokens.borderRadiusMedium,
                            border: `1px solid ${tokens.colorNeutralStroke2}`,
                            boxShadow: tokens.shadow8,
                            cursor: 'crosshair',
                          }}
                        />
                        <canvas
                          ref={canvasRef}
                          style={{ position: 'absolute', left: 0, top: 0, pointerEvents: 'none' }}
                        />
                      </div>
                    ) : (
                      <div style={{ textAlign: 'center', maxWidth: 280 }}>
                        <Camera20Regular
                          style={{ width: 36, height: 36, color: tokens.colorNeutralForeground4, marginBottom: 8 }}
                        />
                        <Body1 block style={{ fontWeight: 500, marginBottom: 4 }}>
                          尚未采集画面
                        </Body1>
                        <Caption1 block style={{ color: tokens.colorNeutralForeground3, marginBottom: 14 }}>
                          点击上方「采屏」预览当前桌面，或直接在右侧下达自然语言任务自动开始观察与操作。
                        </Caption1>
                        <Button appearance="secondary" icon={<Camera20Regular />} onClick={doObserve}>
                          立即采屏
                        </Button>
                      </div>
                    )}
                  </div>
                )}
              </div>

              {/* Right: Task Harness & Timeline */}
              <div className={styles.surfaceCard}>
                <div className={styles.cardHeader}>
                  <Subtitle2>任务执行</Subtitle2>
                  <Badge appearance="tint" color={running ? 'brand' : 'subtle'}>
                    {running ? (paused ? '已暂停' : '运行中') : '就绪'}
                  </Badge>
                </div>

                <div
                  style={{
                    flexShrink: 0,
                    padding: '12px 14px',
                    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
                    display: 'flex',
                    flexDirection: 'column',
                    gap: 10,
                  }}
                >
                  <Textarea
                    resize="none"
                    rows={3}
                    value={taskInput}
                    onChange={(_, d) => setTaskInput(d.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && !e.shiftKey && !running) {
                        e.preventDefault();
                        handleStartAgent();
                      }
                    }}
                    placeholder="输入你想让电脑完成的任务（Enter 开始，Shift+Enter 换行）..."
                  />

                  {mode === 'dry-run' && (
                    <MessageBar intent="warning" layout="multiline">
                      <MessageBarBody>
                        当前为 <b>演练模式 (Dry-run)</b>，只模拟规划不会真正操作电脑。
                        <div style={{ display: 'flex', gap: 6, marginTop: 6 }}>
                          <Button size="small" appearance="primary" onClick={() => setMode('background')}>
                            切到后台执行
                          </Button>
                          {config.safety.allow_drive && (
                            <Button size="small" appearance="secondary" onClick={() => setMode('drive')}>
                              切到接管模式
                            </Button>
                          )}
                        </div>
                      </MessageBarBody>
                    </MessageBar>
                  )}

                  {mode === 'background' && !target && (
                    <MessageBar intent="info" layout="multiline">
                      <MessageBarBody>
                        当前为 <b>后台模式 (Background)</b>，仅支持传统 Win32 绑定窗口，无法在 Chrome / 小红书 / 微信中直接点击打字。
                        {config.safety.allow_drive && (
                          <div style={{ marginTop: 6 }}>
                            <Button size="small" appearance="primary" onClick={() => setMode('drive')}>
                              切到接管模式（允许点击与打字）
                            </Button>
                          </div>
                        )}
                      </MessageBarBody>
                    </MessageBar>
                  )}

                  <div style={{ display: 'flex', gap: 8 }}>
                    {!running ? (
                      <Button
                        style={{ flex: 1 }}
                        appearance={mode === 'dry-run' ? 'secondary' : 'primary'}
                        icon={<Play20Filled />}
                        onClick={() => handleStartAgent()}
                      >
                        {mode === 'dry-run'
                          ? '模拟演练（不执行）'
                          : mode === 'background'
                          ? '开始执行（后台）'
                          : '开始执行（接管键鼠）'}
                      </Button>
                    ) : (
                      <>
                        <Button
                          style={{ flex: 1 }}
                          appearance="secondary"
                          icon={paused ? <Play20Filled /> : <Pause20Regular />}
                          onClick={handleTogglePause}
                        >
                          {paused ? '继续' : '暂停'}
                        </Button>
                        <Button
                          appearance="primary"
                          style={{ flex: 1, backgroundColor: tokens.colorPaletteRedBackground3 }}
                          icon={<Stop20Filled />}
                          onClick={handleStopAgent}
                        >
                          停止
                        </Button>
                      </>
                    )}
                  </div>
                </div>

                <StepTimeline
                  steps={steps}
                  liveEvents={liveEvents}
                  intentPlan={intentPlan}
                  finalAnswer={finalAnswer}
                  reportPath={reportPath}
                  reportUrl={reportUrl}
                  onOpenFullDocument={() => setStageTab('document')}
                  onNotify={notify}
                />

                {running && (
                  <div
                    style={{
                      padding: '10px 12px',
                      borderTop: `1px solid ${tokens.colorNeutralStroke2}`,
                      backgroundColor: tokens.colorNeutralBackground2,
                      display: 'flex',
                      gap: 8,
                    }}
                  >
                    <Input
                      style={{ flex: 1 }}
                      size="small"
                      value={steerInput}
                      onChange={(_, d) => setSteerInput(d.value)}
                      onKeyDown={(e) => e.key === 'Enter' && handleSteer()}
                      placeholder="运行中插话纠偏（下一拍生效）..."
                    />
                    <Button size="small" appearance="secondary" icon={<Send20Regular />} onClick={handleSteer}>
                      发送
                    </Button>
                  </div>
                )}
              </div>
            </div>
          </>
        )}

        {page === 'history' && (
          <div className={styles.historyGrid}>
            <div
              style={{
                borderRight: `1px solid ${tokens.colorNeutralStroke2}`,
                backgroundColor: tokens.colorNeutralBackground1,
                display: 'flex',
                flexDirection: 'column',
                overflow: 'hidden',
              }}
            >
              <div className={styles.cardHeader}>
                <Subtitle2>历史记录 ({runs.length})</Subtitle2>
                {runs.length > 0 && (
                  <Button
                    appearance="subtle"
                    size="small"
                    icon={<Delete20Regular />}
                    onClick={async () => {
                      await invoke('clear_runs');
                      setRuns([]);
                      setSelectedRun(null);
                    }}
                  >
                    清空
                  </Button>
                )}
              </div>
              <div style={{ flex: 1, minHeight: 0, overflowY: 'auto', padding: 10 }}>
                <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                  {runs.length === 0 && (
                    <Caption1 style={{ textAlign: 'center', padding: 24, color: tokens.colorNeutralForeground3 }}>
                      暂无历史任务
                    </Caption1>
                  )}
                  {runs.map((r) => (
                    <Card
                      key={r.id}
                      appearance={selectedRun?.id === r.id ? 'filled-alternative' : 'outline'}
                      onClick={() => setSelectedRun(r)}
                      style={{ flexShrink: 0, padding: '10px 12px', cursor: 'pointer' }}
                    >
                      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 6 }}>
                        <Body1 truncate wrap={false} style={{ fontWeight: 500, fontSize: 13 }}>
                          {r.task}
                        </Body1>
                        <Badge
                          appearance="tint"
                          size="small"
                          style={{ whiteSpace: 'nowrap', flexShrink: 0 }}
                          color={r.status === 'done' ? 'success' : r.status === 'error' ? 'danger' : 'subtle'}
                        >
                          {r.status}
                        </Badge>
                      </div>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3, marginTop: 4 }}>
                        {r.model} · {r.steps.length} 步 · {new Date(r.started_at * 1000).toLocaleTimeString()}
                      </Caption1>
                    </Card>
                  ))}
                </div>
              </div>
            </div>

            <div style={{ display: 'flex', flexDirection: 'column', overflow: 'hidden' }}>
              {selectedRun ? (
                <>
                  <div
                    style={{
                      padding: '14px 20px',
                      borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
                      backgroundColor: tokens.colorNeutralBackground1,
                      display: 'flex',
                      justifyContent: 'space-between',
                      alignItems: 'center',
                    }}
                  >
                    <div>
                      <Subtitle1 block>{selectedRun.task}</Subtitle1>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                        {selectedRun.provider} / {selectedRun.model} · 模式：{selectedRun.mode} · {selectedRun.summary}
                      </Caption1>
                    </div>
                    <Button
                      appearance="primary"
                      icon={<Play20Filled />}
                      onClick={() => {
                        setTaskInput(selectedRun.task);
                        handleStartAgent(selectedRun.task);
                      }}
                    >
                      重新运行
                    </Button>
                  </div>
                  <StepTimeline
                    steps={selectedRun.steps}
                    liveEvents={[]}
                    intentPlan={selectedRun.intent_plan ?? null}
                    finalAnswer={selectedRun.final_answer ?? null}
                    reportPath={selectedRun.report_path ?? null}
                    reportUrl={selectedRun.report_url ?? null}
                    onNotify={notify}
                  />
                </>
              ) : (
                <div
                  style={{
                    flex: 1,
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'center',
                    color: tokens.colorNeutralForeground3,
                  }}
                >
                  <Caption1>选择左侧任意任务查看步骤耗时与执行详情</Caption1>
                </div>
              )}
            </div>
          </div>
        )}

        {page === 'settings' && (
          <SettingsView
            config={config}
            onSaved={(cfg) => setConfig(cfg)}
            notify={notify}
          />
        )}
      </div>

      {/* Slide-out UIA / OCR / Manual Inspector Drawer */}
      <InspectorDrawer
        open={inspectorOpen}
        onClose={() => setInspectorOpen(false)}
        obs={lastObs}
        activeTab={inspectorTab}
        onTabChange={setInspectorTab}
        onHoverElement={setHoveredElId}
        onManualAct={doManualAct}
      />

      {/* Native Fluent Approval Gate Dialog */}
      <ApprovalModal request={approvalReq} onResolve={handleResolveApproval} />
    </div>
  );
}

export default function App() {
  const [dark, setDark] = useState<boolean>(() => localStorage.getItem('wincua_theme') === 'dark');

  function toggleTheme() {
    setDark((prev) => {
      const next = !prev;
      localStorage.setItem('wincua_theme', next ? 'dark' : 'light');
      return next;
    });
  }

  return (
    <FluentProvider theme={dark ? webDarkTheme : webLightTheme}>
      <MainApp dark={dark} onToggleTheme={toggleTheme} />
    </FluentProvider>
  );
}
