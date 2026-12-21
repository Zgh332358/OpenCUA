import React, { useEffect, useState } from 'react';
import {
  Badge,
  Body1,
  Button,
  Caption1,
  Card,
  Divider,
  Dropdown,
  Field,
  Input,
  InteractionTag,
  InteractionTagPrimary,
  InteractionTagSecondary,
  MessageBar,
  MessageBarBody,
  MessageBarTitle,
  Option,
  Radio,
  RadioGroup,
  Slider,
  Spinner,
  Subtitle1,
  Switch,
  Tab,
  TabList,
  TagGroup,
  Title3,
  makeStyles,
  tokens,
} from '@fluentui/react-components';
import {
  Add20Regular,
  Apps20Regular,
  ArrowClockwise20Regular,
  Checkmark20Regular,
  Delete20Regular,
  Desktop20Regular,
  Eye20Regular,
  EyeOff20Regular,
  PlugConnected20Regular,
  Save20Regular,
  Shield20Regular,
  SlideSettings20Regular,
  Window20Regular,
} from '@fluentui/react-icons';
import { invoke } from '../tauri';
import {
  ApprovalPolicy,
  DoctorReport,
  HarnessConfig,
  Mode,
  PingResult,
  PROVIDER_PRESETS,
  VisionModelStatus,
} from '../types';

const useStyles = makeStyles({
  page: {
    height: '100%',
    display: 'flex',
    flexDirection: 'column',
    overflow: 'hidden',
    backgroundColor: tokens.colorNeutralBackground2,
  },
  header: {
    padding: '20px 28px 12px',
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: '12px',
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    backgroundColor: tokens.colorNeutralBackground1,
  },
  scroll: {
    flex: 1,
    overflowY: 'auto',
    padding: '20px 28px 36px',
  },
  container: {
    maxWidth: '860px',
    margin: '0 auto',
    display: 'flex',
    flexDirection: 'column',
    gap: '16px',
  },
  settingCard: {
    padding: '16px 20px',
    backgroundColor: tokens.colorNeutralBackground1,
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    borderRadius: tokens.borderRadiusMedium,
    boxShadow: tokens.shadow2,
  },
  settingRow: {
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: '16px',
  },
  rowLeft: {
    display: 'flex',
    alignItems: 'center',
    gap: '12px',
    minWidth: 0,
  },
  iconBox: {
    width: '32px',
    height: '32px',
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: tokens.colorNeutralBackground3,
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
    color: tokens.colorBrandForeground1,
    flexShrink: 0,
  },
  presetGrid: {
    display: 'grid',
    gridTemplateColumns: 'repeat(3, minmax(0, 1fr))',
    gap: '10px',
  },
  presetCard: {
    padding: '12px 14px',
    cursor: 'pointer',
    borderRadius: tokens.borderRadiusMedium,
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    backgroundColor: tokens.colorNeutralBackground1,
    transitionProperty: 'border-color, background-color',
    transitionDuration: '120ms',
  },
  presetCardActive: {
    border: `1.5px solid ${tokens.colorBrandStroke1}`,
    backgroundColor: tokens.colorBrandBackground2,
  },
  grid2: {
    display: 'grid',
    gridTemplateColumns: 'repeat(2, minmax(0, 1fr))',
    gap: '14px',
  },
  inlineRow: {
    display: 'flex',
    alignItems: 'center',
    gap: '8px',
  },
  tagWrap: {
    display: 'flex',
    flexWrap: 'wrap',
    gap: '6px',
    marginBottom: '10px',
  },
});

interface Props {
  config: HarnessConfig;
  onSaved: (cfg: HarnessConfig) => void;
  notify: (title: string, body?: string, intent?: 'success' | 'error' | 'info') => void;
}

type SettingsTab = 'models' | 'safety' | 'perception' | 'system';

export const SettingsView: React.FC<Props> = ({ config, onSaved, notify }) => {
  const styles = useStyles();
  const [tab, setTab] = useState<SettingsTab>('models');
  const [draft, setDraft] = useState<HarnessConfig>(() => structuredClone(config));
  const [dirty, setDirty] = useState(false);
  const [showKey, setShowKey] = useState(false);
  const [saving, setSaving] = useState(false);

  const [pinging, setPinging] = useState(false);
  const [pingRes, setPingRes] = useState<PingResult | null>(null);

  const [doctor, setDoctor] = useState<DoctorReport | null>(null);
  const [doctorLoading, setDoctorLoading] = useState(false);
  const [visionStatus, setVisionStatus] = useState<VisionModelStatus | null>(null);
  const [visionDownloading, setVisionDownloading] = useState(false);

  const [newBlockedApp, setNewBlockedApp] = useState('');
  const [newKeyword, setNewKeyword] = useState('');
  const [newNoteApp, setNewNoteApp] = useState('');
  const [newNoteText, setNewNoteText] = useState('');

  useEffect(() => {
    setDraft(structuredClone(config));
    setDirty(false);
  }, [config]);

  useEffect(() => {
    loadDoctor();
    loadVisionStatus();
  }, []);

  function updateDraft(updater: (prev: HarnessConfig) => HarnessConfig) {
    setDraft((prev) => updater(prev));
    setDirty(true);
  }

  async function loadVisionStatus() {
    try {
      const v = await invoke<VisionModelStatus>('get_vision_status');
      setVisionStatus(v);
    } catch (_) {}
  }

  async function handleDownloadVision() {
    setVisionDownloading(true);
    try {
      const v = await invoke<VisionModelStatus>('download_vision_models');
      setVisionStatus(v);
      notify('端侧视觉模型就绪', `执行后端：${v.provider} · 共 ${v.total_mb} MB`, 'success');
    } catch (e) {
      notify('下载模型失败', String(e), 'error');
    } finally {
      setVisionDownloading(false);
    }
  }

  async function loadDoctor() {
    setDoctorLoading(true);
    try {
      const rep = await invoke<DoctorReport>('run_doctor');
      setDoctor(rep);
    } catch (_) {
    } finally {
      setDoctorLoading(false);
    }
  }

  function applyPreset(id: string) {
    const p = PROVIDER_PRESETS.find((x) => x.id === id);
    if (!p) return;
    setPingRes(null);
    updateDraft((prev) => ({
      ...prev,
      model: {
        ...prev.model,
        provider: p.id,
        base_url: p.base_url,
        model: p.model,
        send_image: p.send_image,
      },
    }));
  }

  async function handlePing() {
    setPinging(true);
    setPingRes(null);
    try {
      const res = await invoke<PingResult>('test_llm_connection', { modelCfg: draft.model });
      setPingRes(res);
    } catch (e) {
      setPingRes({ ok: false, latency_ms: 0, reply: '', error: String(e) });
    } finally {
      setPinging(false);
    }
  }

  async function handleSave() {
    setSaving(true);
    try {
      const saved = await invoke<HarnessConfig>('save_config', { cfg: draft });
      onSaved(saved);
      setDirty(false);
      notify('设置已保存', '配置已写入本机配置文件并立即生效', 'success');
      loadDoctor();
    } catch (e) {
      notify('保存失败', String(e), 'error');
    } finally {
      setSaving(false);
    }
  }

  function addBlockedApp() {
    const v = newBlockedApp.trim();
    if (!v || draft.safety.blocked_apps.includes(v)) return;
    updateDraft((p) => ({
      ...p,
      safety: { ...p.safety, blocked_apps: [...p.safety.blocked_apps, v] },
    }));
    setNewBlockedApp('');
  }

  function addKeyword() {
    const v = newKeyword.trim();
    if (!v || draft.safety.high_risk_keywords.includes(v)) return;
    updateDraft((p) => ({
      ...p,
      safety: { ...p.safety, high_risk_keywords: [...p.safety.high_risk_keywords, v] },
    }));
    setNewKeyword('');
  }

  function addAppNote() {
    const k = newNoteApp.trim();
    const v = newNoteText.trim();
    if (!k || !v) return;
    updateDraft((p) => ({
      ...p,
      perception: { ...p.perception, app_notes: { ...p.perception.app_notes, [k]: v } },
    }));
    setNewNoteApp('');
    setNewNoteText('');
  }

  function removeAppNote(key: string) {
    updateDraft((p) => {
      const next = { ...p.perception.app_notes };
      delete next[key];
      return { ...p, perception: { ...p.perception, app_notes: next } };
    });
  }

  return (
    <div className={styles.page}>
      <div className={styles.header}>
        <div>
          <Title3 block>设置</Title3>
          <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
            管理大模型连接、安全审批边界、视觉感知参数与系统诊断
          </Caption1>
        </div>
        <div className={styles.inlineRow}>
          {dirty && (
            <Badge appearance="tint" color="warning" shape="rounded">
              有未保存修改
            </Badge>
          )}
          <Button
            appearance="primary"
            icon={saving ? <Spinner size="tiny" /> : <Save20Regular />}
            disabled={saving || !dirty}
            onClick={handleSave}
          >
            保存更改
          </Button>
        </div>
      </div>

      <div
        style={{
          padding: '6px 24px 0',
          backgroundColor: tokens.colorNeutralBackground1,
          borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
        }}
      >
        <TabList selectedValue={tab} onTabSelect={(_, d) => setTab(d.value as SettingsTab)}>
          <Tab value="models" icon={<PlugConnected20Regular />}>
            模型与连接
          </Tab>
          <Tab value="safety" icon={<Shield20Regular />}>
            安全与审批门
          </Tab>
          <Tab value="perception" icon={<SlideSettings20Regular />}>
            感知与应用备注
          </Tab>
          <Tab value="system" icon={<Desktop20Regular />}>
            界面与系统诊断
          </Tab>
        </TabList>
      </div>

      <div className={styles.scroll}>
        <div className={styles.container}>
          {tab === 'models' && (
            <>
              <div className={styles.settingCard}>
                <Subtitle1 block style={{ marginBottom: 4 }}>
                  服务商预设
                </Subtitle1>
                <Caption1 block style={{ color: tokens.colorNeutralForeground3, marginBottom: 14 }}>
                  选择常用模型服务商快速填充地址与推荐模型，或切换到自定义兼容接口
                </Caption1>
                <div className={styles.presetGrid}>
                  {PROVIDER_PRESETS.map((p) => {
                    const active = draft.model.provider === p.id;
                    return (
                      <div
                        key={p.id}
                        onClick={() => applyPreset(p.id)}
                        className={`${styles.presetCard} ${active ? styles.presetCardActive : ''}`}
                      >
                        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                          <Body1 style={{ fontWeight: 600 }}>{p.label}</Body1>
                          {active && <Checkmark20Regular style={{ color: tokens.colorBrandForeground1 }} />}
                        </div>
                        <Caption1 block style={{ color: tokens.colorNeutralForeground3, marginTop: 4 }}>
                          {p.desc}
                        </Caption1>
                      </div>
                    );
                  })}
                </div>
              </div>

              <div className={styles.settingCard} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                <div className={styles.grid2}>
                  <Field label="API Base URL">
                    <Input
                      value={draft.model.base_url}
                      onChange={(_, d) =>
                        updateDraft((p) => ({ ...p, model: { ...p.model, base_url: d.value } }))
                      }
                    />
                  </Field>
                  <Field label="模型名称 (Model ID)">
                    <Input
                      value={draft.model.model}
                      onChange={(_, d) =>
                        updateDraft((p) => ({ ...p, model: { ...p.model, model: d.value } }))
                      }
                    />
                  </Field>
                </div>

                <Field
                  label="API Key"
                  hint={draft.model.provider === 'ollama' ? '本地 Ollama 无需填写 Key' : '仅保存在本机配置文件中'}
                >
                  <div className={styles.inlineRow}>
                    <Input
                      style={{ flex: 1 }}
                      type={showKey ? 'text' : 'password'}
                      value={draft.model.api_key}
                      placeholder="sk-..."
                      onChange={(_, d) =>
                        updateDraft((p) => ({ ...p, model: { ...p.model, api_key: d.value } }))
                      }
                      contentAfter={
                        <Button
                          appearance="transparent"
                          size="small"
                          icon={showKey ? <EyeOff20Regular /> : <Eye20Regular />}
                          onClick={() => setShowKey(!showKey)}
                        />
                      }
                    />
                    <Button
                      appearance="secondary"
                      icon={pinging ? <Spinner size="tiny" /> : <PlugConnected20Regular />}
                      disabled={pinging}
                      onClick={handlePing}
                    >
                      测试连接
                    </Button>
                  </div>
                </Field>

                {pingRes && (
                  <MessageBar intent={pingRes.ok ? 'success' : 'error'}>
                    <MessageBarBody>
                      <MessageBarTitle>{pingRes.ok ? `连接成功 (${pingRes.latency_ms} ms)` : '连接失败'}</MessageBarTitle>
                      {pingRes.ok ? ` 模型回复：${pingRes.reply}` : ` ${pingRes.error}`}
                    </MessageBarBody>
                  </MessageBar>
                )}

                <Divider />

                <div className={styles.grid2}>
                  <Field label={`采样温度 (Temperature): ${draft.model.temperature.toFixed(1)}`}>
                    <Slider
                      min={0}
                      max={1}
                      step={0.1}
                      value={draft.model.temperature}
                      onChange={(_, d) =>
                        updateDraft((p) => ({ ...p, model: { ...p.model, temperature: d.value } }))
                      }
                    />
                  </Field>
                  <Field label="单次任务最大步数 (1–100)">
                    <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                      <Input
                        type="number"
                        min={1}
                        max={100}
                        style={{ flex: 1 }}
                        value={String(draft.model.max_steps)}
                        onChange={(_, d) =>
                          updateDraft((p) => ({
                            ...p,
                            model: { ...p.model, max_steps: Math.max(1, Math.min(100, Number(d.value) || 30)) },
                          }))
                        }
                      />
                      <Button
                        size="small"
                        appearance={draft.model.max_steps === 100 ? 'primary' : 'secondary'}
                        onClick={() =>
                          updateDraft((p) => ({ ...p, model: { ...p.model, max_steps: 100 } }))
                        }
                      >
                        拉满 100
                      </Button>
                    </div>
                  </Field>
                </div>

                <div className={styles.settingRow}>
                  <div>
                    <Body1 block style={{ fontWeight: 500 }}>
                      智能步数调控（自动续步 + 防死循环熔断）
                    </Body1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      任务仍在有效推进时按 +15 步自动续步至硬上限 100 步；若连续 4 步无画面变化或重复相同动作则自动熔断止损，临近上限自动提醒模型收尾交付
                    </Caption1>
                  </div>
                  <Switch
                    checked={draft.model.adaptive_steps ?? true}
                    onChange={(_, d) =>
                      updateDraft((p) => ({ ...p, model: { ...p.model, adaptive_steps: d.checked } }))
                    }
                  />
                </div>

                <div className={styles.settingRow}>
                  <div>
                    <Body1 block style={{ fontWeight: 500 }}>
                      向模型发送屏幕截图 (Vision)
                    </Body1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      DeepSeek 等纯文本模型请关闭此项，系统会自动启用 WinRT OCR + UIA 控件表代替图像
                    </Caption1>
                  </div>
                  <Switch
                    checked={draft.model.send_image}
                    onChange={(_, d) =>
                      updateDraft((p) => ({ ...p, model: { ...p.model, send_image: d.checked } }))
                    }
                  />
                </div>
              </div>
            </>
          )}

          {tab === 'safety' && (
            <>
              <div className={styles.settingCard}>
                <div className={styles.settingRow}>
                  <div className={styles.rowLeft}>
                    <div className={styles.iconBox}>
                      <Shield20Regular />
                    </div>
                    <div>
                      <Body1 block style={{ fontWeight: 600 }}>
                        允许 Drive 模式（接管真实鼠标与键盘）
                      </Body1>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                        关闭后仅允许演练（Dry-run）和后台免抢鼠模式（Background）。任何模式下连按两次 Esc 均可急停。
                      </Caption1>
                    </div>
                  </div>
                  <Switch
                    checked={draft.safety.allow_drive}
                    onChange={(_, d) =>
                      updateDraft((p) => ({ ...p, safety: { ...p.safety, allow_drive: d.checked } }))
                    }
                  />
                </div>
              </div>

              <div className={styles.settingCard}>
                <Subtitle1 block style={{ marginBottom: 6 }}>
                  审批门策略 (Approval Gate)
                </Subtitle1>
                <RadioGroup
                  value={draft.safety.approval_policy}
                  onChange={(_, d) =>
                    updateDraft((p) => ({
                      ...p,
                      safety: { ...p.safety, approval_policy: d.value as ApprovalPolicy },
                    }))
                  }
                >
                  <Radio
                    value="high_risk"
                    label="仅高危动作弹窗确认（推荐）— 常规操作自动放行，删除/支付/发送/危险热键暂停审批"
                  />
                  <Radio
                    value="always"
                    label="每一步动作均弹窗确认 — 执行前附带截图凭证供人工审核，适合高敏操作"
                  />
                  <Radio
                    value="never"
                    label="全自动免确认 — 仅保留双击 Esc 急停和 UIPI 管理员提权拦截"
                  />
                </RadioGroup>

                <Divider style={{ margin: '16px 0' }} />

                <div className={styles.grid2}>
                  <Field label="动作间界面等待时间 (ms)">
                    <Input
                      type="number"
                      min={100}
                      max={5000}
                      step={50}
                      value={String(draft.safety.step_delay_ms)}
                      onChange={(_, d) =>
                        updateDraft((p) => ({
                          ...p,
                          safety: { ...p.safety, step_delay_ms: Number(d.value) || 500 },
                        }))
                      }
                    />
                  </Field>
                  <Field label="审批超时自动拒绝 (秒)">
                    <Input
                      type="number"
                      min={10}
                      max={600}
                      value={String(draft.safety.approval_timeout_secs)}
                      onChange={(_, d) =>
                        updateDraft((p) => ({
                          ...p,
                          safety: { ...p.safety, approval_timeout_secs: Number(d.value) || 120 },
                        }))
                      }
                    />
                  </Field>
                </div>
              </div>

              <div className={styles.settingCard}>
                <Body1 block style={{ fontWeight: 600, marginBottom: 4 }}>
                  受保护禁用应用名单
                </Body1>
                <Caption1 block style={{ color: tokens.colorNeutralForeground3, marginBottom: 10 }}>
                  禁止 Agent 绑定或操作这些密码管理器、钱包等受保护进程
                </Caption1>
                <TagGroup
                  className={styles.tagWrap}
                  onDismiss={(_, { value }) =>
                    updateDraft((p) => ({
                      ...p,
                      safety: {
                        ...p.safety,
                        blocked_apps: p.safety.blocked_apps.filter((x) => x !== value),
                      },
                    }))
                  }
                >
                  {draft.safety.blocked_apps.map((app) => (
                    <InteractionTag key={app} value={app} size="small" appearance="outline">
                      <InteractionTagPrimary>{app}</InteractionTagPrimary>
                      <InteractionTagSecondary aria-label="移除" />
                    </InteractionTag>
                  ))}
                </TagGroup>
                <div className={styles.inlineRow}>
                  <Input
                    style={{ flex: 1 }}
                    value={newBlockedApp}
                    onChange={(_, d) => setNewBlockedApp(d.value)}
                    onKeyDown={(e) => e.key === 'Enter' && addBlockedApp()}
                    placeholder="添加进程名关键词，例如 1password、wechat..."
                  />
                  <Button icon={<Add20Regular />} onClick={addBlockedApp}>
                    添加
                  </Button>
                </div>

                <Divider style={{ margin: '16px 0' }} />

                <Body1 block style={{ fontWeight: 600, marginBottom: 4 }}>
                  高危动作触发词
                </Body1>
                <Caption1 block style={{ color: tokens.colorNeutralForeground3, marginBottom: 10 }}>
                  当控件名称或模型意图命中以下关键词时，自动提升为高风险并拉起审批确认窗
                </Caption1>
                <TagGroup
                  className={styles.tagWrap}
                  onDismiss={(_, { value }) =>
                    updateDraft((p) => ({
                      ...p,
                      safety: {
                        ...p.safety,
                        high_risk_keywords: p.safety.high_risk_keywords.filter((x) => x !== value),
                      },
                    }))
                  }
                >
                  {draft.safety.high_risk_keywords.map((kw) => (
                    <InteractionTag key={kw} value={kw} size="small" appearance="brand">
                      <InteractionTagPrimary>{kw}</InteractionTagPrimary>
                      <InteractionTagSecondary aria-label="移除" />
                    </InteractionTag>
                  ))}
                </TagGroup>
                <div className={styles.inlineRow}>
                  <Input
                    style={{ flex: 1 }}
                    value={newKeyword}
                    onChange={(_, d) => setNewKeyword(d.value)}
                    onKeyDown={(e) => e.key === 'Enter' && addKeyword()}
                    placeholder="添加高危词，例如 下单、publish..."
                  />
                  <Button icon={<Add20Regular />} onClick={addKeyword}>
                    添加
                  </Button>
                </div>
              </div>
            </>
          )}

          {tab === 'perception' && (
            <>
              <div className={styles.settingCard} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                <div className={styles.settingRow}>
                  <div>
                    <Body1 block style={{ fontWeight: 500 }}>
                      截图最大宽度上限
                    </Body1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      越低越省视觉 Token 与编码耗时，1280px 为桌面清晰度与速度的最佳平衡
                    </Caption1>
                  </div>
                  <Dropdown
                    style={{ minWidth: 180 }}
                    value={`${draft.perception.max_width} px`}
                    selectedOptions={[String(draft.perception.max_width)]}
                    onOptionSelect={(_, d) =>
                      updateDraft((p) => ({
                        ...p,
                        perception: { ...p.perception, max_width: Number(d.optionValue) || 1280 },
                      }))
                    }
                  >
                    <Option value="960">960 px（极速省 Token）</Option>
                    <Option value="1280">1280 px（推荐均衡）</Option>
                    <Option value="1600">1600 px（高清）</Option>
                    <Option value="1920">1920 px（全高清）</Option>
                  </Dropdown>
                </div>

                <Divider />

                <div className={styles.settingRow}>
                  <div>
                    <Body1 block style={{ fontWeight: 500 }}>
                      读取 Windows UI Automation 控件树
                    </Body1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      自动跳过密码框，提取按钮与输入框实现后台免鼠标精准操作
                    </Caption1>
                  </div>
                  <Switch
                    checked={draft.perception.include_uia}
                    onChange={(_, d) =>
                      updateDraft((p) => ({ ...p, perception: { ...p.perception, include_uia: d.checked } }))
                    }
                  />
                </div>

                <div className={styles.settingRow}>
                  <div>
                    <Body1 block style={{ fontWeight: 500 }}>
                      Set-of-Mark (#id) 视觉编号烘焙
                    </Body1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      将控件编号直接画在发给大模型的截图上，降低坐标偏差
                    </Caption1>
                  </div>
                  <Switch
                    checked={draft.perception.draw_som}
                    onChange={(_, d) =>
                      updateDraft((p) => ({ ...p, perception: { ...p.perception, draw_som: d.checked } }))
                    }
                  />
                </div>

                <div className={styles.settingRow}>
                  <div>
                    <Body1 block style={{ fontWeight: 500 }}>
                      Windows 原生 WinRT OCR 文本兜底
                    </Body1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      对自绘界面、Canvas、Electron 网页中缺失的 UIA 节点补充文字坐标
                    </Caption1>
                  </div>
                  <Switch
                    checked={draft.perception.include_ocr}
                    onChange={(_, d) =>
                      updateDraft((p) => ({ ...p, perception: { ...p.perception, include_ocr: d.checked } }))
                    }
                  />
                </div>

                <Divider />

                <div className={styles.settingRow}>
                  <div>
                    <Body1 block style={{ fontWeight: 500 }}>
                      3 级注意力减熵优先（Text-First，按需局部高清看图）
                    </Body1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      优先用注意力筛选后的无损空间文本骨架驱动决策（可压缩 75%–90% 上下文）；遇到图标/纯图盲区时自动按需裁切高清 ROI
                    </Caption1>
                  </div>
                  <Switch
                    checked={draft.perception.text_first_compression !== false}
                    onChange={(_, d) =>
                      updateDraft((p) => ({
                        ...p,
                        perception: { ...p.perception, text_first_compression: d.checked },
                      }))
                    }
                  />
                </div>
              </div>

              <div className={styles.settingCard}>
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap', marginBottom: 10 }}>
                  <div>
                    <Subtitle1 block>端侧视觉模型（OmniParser v2 + PP-OCRv5 Mobile）</Subtitle1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      本地 ONNX Runtime（DirectML GPU 加速）+ 8×4 视频级帧差增量缓存；自动识别无字图标、小红书热词搜索框与中英文文本
                    </Caption1>
                  </div>
                  <Button
                    appearance={visionStatus?.ready_all ? 'secondary' : 'primary'}
                    disabled={visionDownloading}
                    icon={visionDownloading ? <Spinner size="tiny" /> : <ArrowClockwise20Regular />}
                    onClick={handleDownloadVision}
                  >
                    {visionDownloading
                      ? '正在下载并加载...'
                      : visionStatus?.ready_all
                      ? '重新检测 / 重载模型'
                      : '一键下载完整端侧模型'}
                  </Button>
                </div>

                {visionStatus && (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                    <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
                      <Badge appearance="tint" color={visionStatus.ready_all ? 'success' : 'warning'}>
                        {visionStatus.ready_all ? `全部就绪 (${visionStatus.total_mb} MB)` : '未完整安装（当前回退 WinRT OCR）'}
                      </Badge>
                      <Badge appearance="outline" color="informative">
                        加速后端：{visionStatus.provider}
                      </Badge>
                      <Badge appearance="tint" color={visionStatus.icon_detect_ready ? 'success' : 'subtle'}>
                        OmniParser v2 控件框: {visionStatus.icon_detect_ready ? '已就绪' : '缺失'}
                      </Badge>
                      <Badge
                        appearance="tint"
                        color={visionStatus.ocr_det_ready && visionStatus.ocr_rec_ready && visionStatus.dict_ready ? 'success' : 'subtle'}
                      >
                        PP-OCRv5 Mobile: {visionStatus.ocr_det_ready && visionStatus.ocr_rec_ready && visionStatus.dict_ready ? '已就绪' : '缺失'}
                      </Badge>
                    </div>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3, fontFamily: 'Consolas, monospace' }}>
                      模型目录：{visionStatus.models_dir}
                    </Caption1>
                  </div>
                )}
              </div>

              <div className={styles.settingCard}>
                <div className={styles.rowLeft} style={{ marginBottom: 12 }}>
                  <div className={styles.iconBox}>
                    <Apps20Regular />
                  </div>
                  <div>
                    <Body1 block style={{ fontWeight: 600 }}>
                      应用专属备注 (App Notes)
                    </Body1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      仅在绑定操作特定应用时附加给模型，例如邮件签名规范或特定软件操作偏好
                    </Caption1>
                  </div>
                </div>

                <div style={{ display: 'flex', flexDirection: 'column', gap: 8, marginBottom: 12 }}>
                  {Object.entries(draft.perception.app_notes).length === 0 && (
                    <Caption1 style={{ color: tokens.colorNeutralForeground4 }}>暂无应用备注</Caption1>
                  )}
                  {Object.entries(draft.perception.app_notes).map(([app, note]) => (
                    <Card
                      key={app}
                      appearance="subtle"
                      style={{
                        padding: '8px 12px',
                        flexDirection: 'row',
                        alignItems: 'center',
                        justifyContent: 'space-between',
                      }}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                        <Badge appearance="tint" color="brand">
                          {app}
                        </Badge>
                        <Body1>{note}</Body1>
                      </div>
                      <Button
                        appearance="subtle"
                        size="small"
                        icon={<Delete20Regular />}
                        onClick={() => removeAppNote(app)}
                      />
                    </Card>
                  ))}
                </div>

                <div className={styles.inlineRow}>
                  <Input
                    style={{ width: 150 }}
                    value={newNoteApp}
                    onChange={(_, d) => setNewNoteApp(d.value)}
                    placeholder="进程名如 notepad"
                  />
                  <Input
                    style={{ flex: 1 }}
                    value={newNoteText}
                    onChange={(_, d) => setNewNoteText(d.value)}
                    onKeyDown={(e) => e.key === 'Enter' && addAppNote()}
                    placeholder="输入该应用的专属提示词..."
                  />
                  <Button icon={<Add20Regular />} onClick={addAppNote}>
                    添加
                  </Button>
                </div>
              </div>
            </>
          )}

          {tab === 'system' && (
            <>
              <div className={styles.settingCard} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                <div className={styles.settingRow}>
                  <div className={styles.rowLeft}>
                    <div className={styles.iconBox}>
                      <Window20Regular />
                    </div>
                    <div>
                      <Body1 block style={{ fontWeight: 500 }}>
                        Drive 模式运行时自动最小化主窗口
                      </Body1>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                        避免控制台挡住目标桌面；触发审批门或任务完成时会自动恢复弹出
                      </Caption1>
                    </div>
                  </div>
                  <Switch
                    checked={draft.ui.auto_hide_on_drive}
                    onChange={(_, d) =>
                      updateDraft((p) => ({ ...p, ui: { ...p.ui, auto_hide_on_drive: d.checked } }))
                    }
                  />
                </div>

                <div className={styles.settingRow}>
                  <div className={styles.rowLeft}>
                    <div className={styles.iconBox}>
                      <Desktop20Regular />
                    </div>
                    <div>
                      <Body1 block style={{ fontWeight: 500 }}>
                        任务运行时自动显示桌面悬浮状态条
                      </Body1>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                        置顶且鼠标穿透，随时展示当前进度与双击 Esc 急停提示
                      </Caption1>
                    </div>
                  </div>
                  <Switch
                    checked={draft.ui.show_overlay_on_run}
                    onChange={(_, d) =>
                      updateDraft((p) => ({ ...p, ui: { ...p.ui, show_overlay_on_run: d.checked } }))
                    }
                  />
                </div>

                <Divider />

                <div className={styles.settingRow}>
                  <div>
                    <Body1 block style={{ fontWeight: 500 }}>
                      启动默认运行模式
                    </Body1>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                      推荐使用 Dry-run 或 Background 以防误触
                    </Caption1>
                  </div>
                  <Dropdown
                    style={{ minWidth: 180 }}
                    value={
                      draft.ui.default_mode === 'dry-run'
                        ? 'Dry-run（安全演练）'
                        : draft.ui.default_mode === 'background'
                        ? 'Background（后台操作）'
                        : 'Drive（真实键鼠）'
                    }
                    selectedOptions={[draft.ui.default_mode]}
                    onOptionSelect={(_, d) =>
                      updateDraft((p) => ({ ...p, ui: { ...p.ui, default_mode: (d.optionValue as Mode) || 'dry-run' } }))
                    }
                  >
                    <Option value="dry-run">Dry-run（安全演练）</Option>
                    <Option value="background">Background（后台操作）</Option>
                    <Option value="drive">Drive（真实键鼠）</Option>
                  </Dropdown>
                </div>
              </div>

              <div className={styles.settingCard}>
                <div className={styles.settingRow} style={{ marginBottom: 14 }}>
                  <Subtitle1>系统健康诊断 (Doctor)</Subtitle1>
                  <Button
                    appearance="subtle"
                    size="small"
                    icon={doctorLoading ? <Spinner size="tiny" /> : <ArrowClockwise20Regular />}
                    onClick={loadDoctor}
                  >
                    重新检测
                  </Button>
                </div>

                {doctor && (
                  <div className={styles.grid2}>
                    <Card appearance="subtle" style={{ padding: '10px 14px' }}>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>全局安全钩子 (Esc×2)</Caption1>
                      <div style={{ marginTop: 4 }}>
                        <Badge appearance="tint" color={doctor.hooks_alive ? 'success' : 'danger'}>
                          {doctor.hooks_alive ? '正常运行' : '未激活'}
                        </Badge>
                      </div>
                    </Card>

                    <Card appearance="subtle" style={{ padding: '10px 14px' }}>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>大模型配置</Caption1>
                      <div style={{ marginTop: 4 }}>
                        <Badge appearance="tint" color={doctor.model_configured ? 'success' : 'warning'}>
                          {doctor.model_configured ? '已配置就绪' : '待填写 API Key'}
                        </Badge>
                      </div>
                    </Card>

                    <Card appearance="subtle" style={{ padding: '10px 14px' }}>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>显示器 / 物理分辨率</Caption1>
                      <Body1 block style={{ marginTop: 4, fontWeight: 500 }}>
                        {doctor.displays.length} 屏 ·{' '}
                        {doctor.displays[0] ? `${doctor.displays[0].width} × ${doctor.displays[0].height}` : '-'}
                      </Body1>
                    </Card>

                    <Card appearance="subtle" style={{ padding: '10px 14px' }}>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>已枚举可见窗口</Caption1>
                      <Body1 block style={{ marginTop: 4, fontWeight: 500 }}>
                        {doctor.window_count} 个窗口
                      </Body1>
                    </Card>

                    <Card appearance="subtle" style={{ padding: '10px 14px', gridColumn: '1 / -1' }}>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>配置文件位置</Caption1>
                      <Caption1 block style={{ marginTop: 4, fontFamily: 'Consolas, monospace', wordBreak: 'break-all' }}>
                        {doctor.config_path}
                      </Caption1>
                    </Card>
                  </div>
                )}
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
};
