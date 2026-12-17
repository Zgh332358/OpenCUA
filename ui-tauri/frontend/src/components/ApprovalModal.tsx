import React, { useEffect, useState } from 'react';
import {
  Badge,
  Body1,
  Button,
  Caption1,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  ProgressBar,
  tokens,
} from '@fluentui/react-components';
import {
  Checkmark20Regular,
  DismissCircle20Regular,
  ShieldTask20Regular,
} from '@fluentui/react-icons';
import { ApprovalRequest } from '../types';

interface Props {
  request: ApprovalRequest | null;
  onResolve: (
    id: string,
    decision: 'approve_once' | 'approve_run' | 'reject' | 'abort',
    note?: string
  ) => void;
}

export const ApprovalModal: React.FC<Props> = ({ request, onResolve }) => {
  const [rejectNote, setRejectNote] = useState('');
  const [remaining, setRemaining] = useState(0);

  useEffect(() => {
    if (!request) return;
    setRejectNote('');
    setRemaining(request.timeout_secs || 120);
    const timer = setInterval(() => {
      setRemaining((r) => (r > 0 ? r - 1 : 0));
    }, 1000);
    return () => clearInterval(timer);
  }, [request]);

  if (!request) return null;

  const isHigh = request.risk_level === 'high';
  const total = Math.max(1, request.timeout_secs || 120);

  return (
    <Dialog open modalType="alert">
      <DialogSurface style={{ maxWidth: 580 }}>
        <DialogBody>
          <DialogTitle>
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12 }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <ShieldTask20Regular
                  style={{ color: isHigh ? tokens.colorPaletteRedForeground1 : tokens.colorPaletteMarigoldForeground1 }}
                />
                <span>操作审批确认 · 第 {request.step} 步</span>
              </div>
              <Badge appearance="tint" color={isHigh ? 'danger' : 'warning'}>
                {isHigh ? '高风险拦截' : '人工审批'} · {remaining}s
              </Badge>
            </div>
          </DialogTitle>

          <DialogContent style={{ display: 'flex', flexDirection: 'column', gap: 12, paddingTop: 6 }}>
            <ProgressBar
              value={remaining / total}
              color={isHigh ? 'error' : 'warning'}
              thickness="medium"
            />

            <MessageBar intent={isHigh ? 'error' : 'warning'}>
              <MessageBarBody>{request.risk_reason}</MessageBarBody>
            </MessageBar>

            {request.thought && (
              <div
                style={{
                  padding: '10px 12px',
                  borderRadius: tokens.borderRadiusMedium,
                  backgroundColor: tokens.colorNeutralBackground3,
                }}
              >
                <Caption1 block style={{ color: tokens.colorNeutralForeground3, marginBottom: 4 }}>
                  意图说明
                </Caption1>
                <Body1>{request.thought}</Body1>
              </div>
            )}

            {request.jpeg_base64 && (
              <div
                style={{
                  borderRadius: tokens.borderRadiusMedium,
                  overflow: 'hidden',
                  border: `1px solid ${tokens.colorNeutralStroke2}`,
                  backgroundColor: tokens.colorNeutralBackground4,
                }}
              >
                <img
                  src={`data:image/jpeg;base64,${request.jpeg_base64}`}
                  alt="屏幕视觉凭证"
                  style={{ display: 'block', width: '100%', maxHeight: 200, objectFit: 'contain' }}
                />
              </div>
            )}

            <div>
              <Caption1 block style={{ color: tokens.colorNeutralForeground3, marginBottom: 4 }}>
                待执行动作（{request.actions.length} 项）
              </Caption1>
              <pre
                style={{
                  margin: 0,
                  padding: '8px 10px',
                  borderRadius: tokens.borderRadiusMedium,
                  backgroundColor: tokens.colorNeutralBackground3,
                  fontSize: 12,
                  fontFamily: 'Consolas, monospace',
                  overflowX: 'auto',
                  maxHeight: 110,
                }}
              >
                {JSON.stringify(request.actions, null, 2)}
              </pre>
            </div>

            <Field label="拒绝反馈（可选，拒绝后会告知模型重新规划）">
              <Input
                value={rejectNote}
                onChange={(_, d) => setRejectNote(d.value)}
                placeholder="例如：不要点删除按钮，请点击取消"
              />
            </Field>
          </DialogContent>

          <DialogActions style={{ justifyContent: 'space-between', paddingTop: 8 }}>
            <div style={{ display: 'flex', gap: 8 }}>
              <Button
                appearance="subtle"
                icon={<DismissCircle20Regular />}
                onClick={() => onResolve(request.id, 'abort', rejectNote || undefined)}
              >
                中止任务
              </Button>
              <Button
                appearance="secondary"
                onClick={() => onResolve(request.id, 'reject', rejectNote || undefined)}
              >
                拒绝并重试
              </Button>
            </div>

            <div style={{ display: 'flex', gap: 8 }}>
              <Button
                appearance="secondary"
                onClick={() => onResolve(request.id, 'approve_run')}
              >
                本任务均允许
              </Button>
              <Button
                appearance="primary"
                icon={<Checkmark20Regular />}
                onClick={() => onResolve(request.id, 'approve_once')}
              >
                允许本次
              </Button>
            </div>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  );
};
