import React from 'react';
import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
  Badge,
  Body1,
  Caption1,
  tokens,
} from '@fluentui/react-components';
import {
  CheckmarkCircle16Filled,
  DismissCircle16Filled,
  ShieldError16Regular,
  TaskListSquareLtr24Regular,
} from '@fluentui/react-icons';
import { IntentPlan, StepRecord } from '../types';
import { DeliverableViewer } from './DeliverableViewer';

interface Props {
  steps: StepRecord[];
  liveEvents: { ts: string; kind: string; message: string }[];
  intentPlan?: IntentPlan | null;
  finalAnswer?: string | null;
  reportPath?: string | null;
  reportUrl?: string | null;
  onOpenFullDocument?: () => void;
  onNotify?: (title: string, body?: string, intent?: 'success' | 'error' | 'info') => void;
}

const ROUTE_LABELS: Record<string, string> = {
  unified_react: '统一自主 ReAct 闭环',
  web_research: 'L1 纯文本网页检索',
  hybrid_web_and_browser: 'L1 检索 + 浏览器直达',
  cli_task: 'L1 受限终端沙箱',
  gui_agent: 'GUI 注意力减熵交互',
};

const DELIVERABLE_LABELS: Record<string, string> = {
  action_only: '纯动作执行',
  read_and_summarize: '读取并汇总回复',
  produce_artifact: '产出文件/内容',
};

export const StepTimeline: React.FC<Props> = ({
  steps,
  liveEvents,
  intentPlan,
  finalAnswer,
  reportPath,
  reportUrl,
  onOpenFullDocument,
  onNotify,
}) => {
  if (steps.length === 0 && liveEvents.length === 0 && !intentPlan && !finalAnswer) {
    return (
      <div
        style={{
          flex: 1,
          minHeight: 0,
          display: 'flex',
          flexDirection: 'column',
          alignItems: 'center',
          justifyContent: 'center',
          padding: 28,
          textAlign: 'center',
          color: tokens.colorNeutralForeground3,
          gap: 8,
        }}
      >
        <TaskListSquareLtr24Regular style={{ width: 32, height: 32, opacity: 0.6 }} />
        <Body1 style={{ fontWeight: 500, color: tokens.colorNeutralForeground2 }}>等待任务开始</Body1>
        <Caption1 style={{ maxWidth: 280, lineHeight: 1.5 }}>
          每一步的意图拆解、执行耗时、减熵压缩率、最终交付文档及链接都会清晰呈现在这里。
        </Caption1>
      </div>
    );
  }

  return (
    /* Block-level scroll container prevents Flexbox from shrinking or clipping child cards */
    <div
      style={{
        flex: 1,
        minHeight: 0,
        overflowY: 'auto',
        overflowX: 'hidden',
        padding: '12px 14px',
      }}
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 10, minWidth: 0 }}>
        {/* Stage 1 Intent Decomposition & Output Contract Box */}
        {intentPlan && (
          <div
            style={{
              flexShrink: 0,
              minWidth: 0,
              padding: '10px 12px',
              borderRadius: tokens.borderRadiusMedium,
              border: `1px solid ${tokens.colorBrandStroke2}`,
              backgroundColor: tokens.colorBrandBackground2,
              display: 'flex',
              flexDirection: 'column',
              gap: 6,
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
              <Badge appearance="filled" color="brand" size="small" style={{ whiteSpace: 'nowrap', flexShrink: 0 }}>
                意图拆解
              </Badge>
              <Badge appearance="tint" color="brand" size="small" style={{ whiteSpace: 'nowrap', flexShrink: 0 }}>
                {ROUTE_LABELS[intentPlan.route] || intentPlan.route}
              </Badge>
              <Badge appearance="outline" size="small" style={{ whiteSpace: 'nowrap', flexShrink: 0 }}>
                {DELIVERABLE_LABELS[intentPlan.deliverable] || intentPlan.deliverable}
              </Badge>
            </div>
            <Body1
              style={{
                fontWeight: 600,
                fontSize: 13,
                lineHeight: 1.5,
                color: tokens.colorBrandForeground2,
                wordBreak: 'break-word',
              }}
            >
              {intentPlan.goal}
            </Body1>
            {intentPlan.attention_hints && intentPlan.attention_hints.length > 0 && (
              <Caption1 style={{ color: tokens.colorNeutralForeground2, lineHeight: 1.45, wordBreak: 'break-word' }}>
                注意力锚点：{intentPlan.attention_hints.join(' · ')}
              </Caption1>
            )}
          </div>
        )}

        {/* Stage 3 Final Deliverable Summary + Document Link */}
        {finalAnswer && (
          <DeliverableViewer
            compact
            answer={finalAnswer}
            intentGoal={intentPlan?.goal}
            reportPath={reportPath}
            reportUrl={reportUrl}
            onOpenFull={onOpenFullDocument}
            onNotify={onNotify}
          />
        )}

        {/* Step Execution Trace */}
        {steps.length > 0 && (
          <Accordion
            multiple
            collapsible
            defaultOpenItems={steps.map((s) => s.step)}
            style={{ display: 'flex', flexDirection: 'column', gap: 8, minWidth: 0 }}
          >
            {steps.map((s) => {
              const failed = s.results.some((r) => r.startsWith('FAIL') || r.startsWith('REJECTED'));
              const duplicateFinalReply = Boolean(finalAnswer && s.reply && s.reply.trim() === finalAnswer.trim());

              return (
                <div
                  key={s.step}
                  style={{
                    flexShrink: 0,
                    minWidth: 0,
                    backgroundColor: tokens.colorNeutralBackground1,
                    border: `1px solid ${tokens.colorNeutralStroke2}`,
                    borderRadius: tokens.borderRadiusMedium,
                  }}
                >
                  <AccordionItem value={s.step}>
                    <AccordionHeader size="small">
                      <div
                        style={{
                          width: '100%',
                          minWidth: 0,
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          flexWrap: 'wrap',
                          columnGap: 8,
                          rowGap: 4,
                          paddingRight: 4,
                        }}
                      >
                        <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap', minWidth: 0 }}>
                          {failed ? (
                            <DismissCircle16Filled
                              style={{ color: tokens.colorPaletteRedForeground1, flexShrink: 0 }}
                            />
                          ) : (
                            <CheckmarkCircle16Filled
                              style={{ color: tokens.colorPaletteGreenForeground1, flexShrink: 0 }}
                            />
                          )}
                          <Body1 style={{ fontWeight: 600, fontSize: 13, whiteSpace: 'nowrap', flexShrink: 0 }}>
                            {s.step === 0 ? '前置动作' : `步骤 ${s.step}`}
                          </Body1>
                          {s.risk_level === 'high' && (
                            <Badge
                              appearance="tint"
                              color="danger"
                              size="small"
                              icon={<ShieldError16Regular />}
                              style={{ whiteSpace: 'nowrap', flexShrink: 0 }}
                            >
                              高危
                            </Badge>
                          )}
                          {s.approved === true && (
                            <Badge
                              appearance="tint"
                              color="success"
                              size="small"
                              style={{ whiteSpace: 'nowrap', flexShrink: 0 }}
                            >
                              已审批
                            </Badge>
                          )}
                          {s.approved === false && (
                            <Badge
                              appearance="tint"
                              color="danger"
                              size="small"
                              style={{ whiteSpace: 'nowrap', flexShrink: 0 }}
                            >
                              已拒绝
                            </Badge>
                          )}
                          {typeof s.compression_pct === 'number' && s.compression_pct > 0 && (
                            <Badge
                              appearance="tint"
                              color="informative"
                              size="small"
                              style={{ whiteSpace: 'nowrap', flexShrink: 0 }}
                            >
                              减熵 -{s.compression_pct}%
                            </Badge>
                          )}
                        </div>

                        <Caption1
                          style={{
                            color: tokens.colorNeutralForeground3,
                            fontFamily: 'Consolas, monospace',
                            fontSize: 11,
                            whiteSpace: 'nowrap',
                            flexShrink: 0,
                            marginLeft: 'auto',
                          }}
                        >
                          观 {s.observe_ms}ms · 思{' '}
                          {s.llm_ms >= 1000 ? `${(s.llm_ms / 1000).toFixed(1)}s` : `${s.llm_ms}ms`} · 行 {s.act_ms}ms
                        </Caption1>
                      </div>
                    </AccordionHeader>

                    <AccordionPanel
                      style={{
                        padding: '0 14px 12px',
                        display: 'flex',
                        flexDirection: 'column',
                        gap: 8,
                        minWidth: 0,
                      }}
                    >
                      {s.thought && (
                        <Body1
                          style={{
                            fontSize: 12.5,
                            lineHeight: 1.55,
                            color: tokens.colorNeutralForeground2,
                            wordBreak: 'break-word',
                          }}
                        >
                          {s.thought}
                        </Body1>
                      )}

                      {s.actions.length > 0 && (
                        <div style={{ display: 'flex', flexDirection: 'column', gap: 6, minWidth: 0 }}>
                          {s.actions.map((a, idx) => (
                            <code
                              key={idx}
                              style={{
                                display: 'block',
                                width: '100%',
                                maxWidth: '100%',
                                boxSizing: 'border-box',
                                padding: '6px 8px',
                                borderRadius: tokens.borderRadiusSmall,
                                backgroundColor: tokens.colorNeutralBackground3,
                                border: `1px solid ${tokens.colorNeutralStroke2}`,
                                fontSize: 11,
                                lineHeight: 1.45,
                                fontFamily: 'Consolas, monospace',
                                color: tokens.colorBrandForeground1,
                                whiteSpace: 'pre-wrap',
                                wordBreak: 'break-all',
                                overflowWrap: 'anywhere',
                              }}
                            >
                              {JSON.stringify(a)}
                            </code>
                          ))}
                        </div>
                      )}

                      {s.results.length > 0 && (
                        <div style={{ display: 'flex', flexDirection: 'column', gap: 4, minWidth: 0 }}>
                          {s.results.map((r, idx) => {
                            const isErr = r.startsWith('FAIL') || r.startsWith('REJECTED');
                            return (
                              <div
                                key={idx}
                                style={{
                                  padding: '5px 8px',
                                  borderRadius: tokens.borderRadiusSmall,
                                  fontSize: 11.5,
                                  lineHeight: 1.45,
                                  fontFamily: 'Consolas, monospace',
                                  whiteSpace: 'pre-wrap',
                                  wordBreak: 'break-all',
                                  overflowWrap: 'anywhere',
                                  maxHeight: 140,
                                  overflowY: 'auto',
                                  backgroundColor: isErr
                                    ? tokens.colorPaletteRedBackground1
                                    : tokens.colorNeutralBackground2,
                                  color: isErr
                                    ? tokens.colorPaletteRedForeground1
                                    : tokens.colorNeutralForeground2,
                                }}
                              >
                                {r}
                              </div>
                            );
                          })}
                        </div>
                      )}

                      {s.reply && s.actions.length === 0 && !duplicateFinalReply && (
                        <div
                          style={{
                            padding: '8px 10px',
                            borderRadius: tokens.borderRadiusMedium,
                            backgroundColor: tokens.colorBrandBackground2,
                            color: tokens.colorBrandForeground2,
                            fontSize: 12.5,
                            lineHeight: 1.55,
                            whiteSpace: 'pre-wrap',
                            wordBreak: 'break-word',
                          }}
                        >
                          {s.reply}
                        </div>
                      )}
                    </AccordionPanel>
                  </AccordionItem>
                </div>
              );
            })}
          </Accordion>
        )}

        {/* Live Status Log */}
        {liveEvents.length > 0 && (
          <div style={{ flexShrink: 0, display: 'flex', flexDirection: 'column', gap: 4, marginTop: 2, minWidth: 0 }}>
            {liveEvents.slice(0, 6).map((ev, i) => (
              <Caption1
                key={i}
                style={{
                  padding: '5px 10px',
                  borderRadius: tokens.borderRadiusSmall,
                  backgroundColor: tokens.colorNeutralBackground2,
                  wordBreak: 'break-word',
                  color:
                    ev.kind === 'error'
                      ? tokens.colorPaletteRedForeground1
                      : ev.kind === 'done'
                      ? tokens.colorPaletteGreenForeground1
                      : tokens.colorNeutralForeground3,
                }}
              >
                <span style={{ fontFamily: 'Consolas, monospace', marginRight: 6 }}>{ev.ts}</span>
                {ev.message}
              </Caption1>
            ))}
          </div>
        )}
      </div>
    </div>
  );
};
