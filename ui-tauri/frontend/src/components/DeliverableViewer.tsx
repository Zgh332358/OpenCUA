import React from 'react';
import {
  Badge,
  Body1,
  Button,
  Caption1,
  Link,
  Subtitle2,
  Tooltip,
  tokens,
} from '@fluentui/react-components';
import {
  Copy16Regular,
  DocumentText20Regular,
  FolderOpen16Regular,
  FullScreenMaximize16Regular,
  Link16Regular,
  Open16Regular,
} from '@fluentui/react-icons';
import { invoke } from '../tauri';

interface Props {
  answer: string;
  task?: string;
  intentGoal?: string;
  reportPath?: string | null;
  reportUrl?: string | null;
  compact?: boolean;
  onOpenFull?: () => void;
  onNotify?: (title: string, body?: string, intent?: 'success' | 'error' | 'info') => void;
}

async function openExternalLink(
  target: string,
  onNotify?: (title: string, body?: string, intent?: 'success' | 'error' | 'info') => void
) {
  try {
    await invoke('open_external', { target });
  } catch (e) {
    onNotify?.('打开链接失败', String(e), 'error');
  }
}

async function revealLocalFile(
  path: string,
  onNotify?: (title: string, body?: string, intent?: 'success' | 'error' | 'info') => void
) {
  try {
    await invoke('reveal_path', { path });
  } catch (e) {
    onNotify?.('定位文件失败', String(e), 'error');
  }
}

/** Render inline markdown: [label](https://...), **bold**, `code`, and bare https://... URLs */
function renderInline(
  text: string,
  onNotify?: (title: string, body?: string, intent?: 'success' | 'error' | 'info') => void
): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  const tokenRegex =
    /(\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)|\*\*([^*]+)\*\*|`([^`]+)`|(https?:\/\/[^\s)<>\]"'，。；）]+))/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let key = 0;

  while ((match = tokenRegex.exec(text)) !== null) {
    if (match.index > lastIndex) {
      nodes.push(<React.Fragment key={key++}>{text.slice(lastIndex, match.index)}</React.Fragment>);
    }

    if (match[2] && match[3]) {
      const label = match[2];
      const url = match[3];
      nodes.push(
        <Link
          key={key++}
          href={url}
          onClick={(e) => {
            e.preventDefault();
            openExternalLink(url, onNotify);
          }}
          style={{ wordBreak: 'break-all' }}
        >
          {label}
        </Link>
      );
    } else if (match[4]) {
      nodes.push(<strong key={key++}>{match[4]}</strong>);
    } else if (match[5]) {
      nodes.push(
        <code
          key={key++}
          style={{
            padding: '1px 5px',
            borderRadius: tokens.borderRadiusSmall,
            backgroundColor: tokens.colorNeutralBackground3,
            fontFamily: 'Consolas, monospace',
            fontSize: '0.9em',
          }}
        >
          {match[5]}
        </code>
      );
    } else if (match[6]) {
      const url = match[6];
      nodes.push(
        <Link
          key={key++}
          href={url}
          onClick={(e) => {
            e.preventDefault();
            openExternalLink(url, onNotify);
          }}
          style={{ wordBreak: 'break-all' }}
        >
          {url}
        </Link>
      );
    }
    lastIndex = tokenRegex.lastIndex;
  }

  if (lastIndex < text.length) {
    nodes.push(<React.Fragment key={key++}>{text.slice(lastIndex)}</React.Fragment>);
  }
  return nodes;
}

function renderMarkdownBlocks(
  markdown: string,
  onNotify?: (title: string, body?: string, intent?: 'success' | 'error' | 'info') => void
): React.ReactNode[] {
  const lines = markdown.split(/\r?\n/);
  const blocks: React.ReactNode[] = [];
  let listItems: string[] = [];
  let blockKey = 0;

  const flushList = () => {
    if (listItems.length === 0) return;
    blocks.push(
      <ul
        key={`ul-${blockKey++}`}
        style={{
          margin: '6px 0 10px',
          paddingLeft: 20,
          display: 'flex',
          flexDirection: 'column',
          gap: 5,
        }}
      >
        {listItems.map((item, idx) => (
          <li key={idx} style={{ lineHeight: 1.65 }}>
            {renderInline(item, onNotify)}
          </li>
        ))}
      </ul>
    );
    listItems = [];
  };

  for (const raw of lines) {
    const line = raw.trim();
    if (!line) {
      flushList();
      continue;
    }
    if (line === '---' || line === '***') {
      flushList();
      blocks.push(
        <hr
          key={`hr-${blockKey++}`}
          style={{
            border: 'none',
            borderTop: `1px solid ${tokens.colorNeutralStroke2}`,
            margin: '12px 0',
          }}
        />
      );
      continue;
    }
    if (line.startsWith('### ')) {
      flushList();
      blocks.push(
        <div
          key={`h3-${blockKey++}`}
          style={{
            fontSize: 14,
            fontWeight: 600,
            marginTop: 12,
            marginBottom: 4,
            color: tokens.colorNeutralForeground1,
          }}
        >
          {renderInline(line.slice(4), onNotify)}
        </div>
      );
      continue;
    }
    if (line.startsWith('## ')) {
      flushList();
      blocks.push(
        <div
          key={`h2-${blockKey++}`}
          style={{
            fontSize: 15.5,
            fontWeight: 600,
            marginTop: 14,
            marginBottom: 6,
            paddingBottom: 4,
            borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
            color: tokens.colorNeutralForeground1,
          }}
        >
          {renderInline(line.slice(3), onNotify)}
        </div>
      );
      continue;
    }
    if (line.startsWith('# ')) {
      flushList();
      blocks.push(
        <div
          key={`h1-${blockKey++}`}
          style={{
            fontSize: 17,
            fontWeight: 700,
            marginTop: 10,
            marginBottom: 8,
            color: tokens.colorNeutralForeground1,
          }}
        >
          {renderInline(line.slice(2), onNotify)}
        </div>
      );
      continue;
    }
    const bulletMatch = line.match(/^([-*•]|\d+\.)\s+(.*)$/);
    if (bulletMatch) {
      listItems.push(bulletMatch[2]);
      continue;
    }
    flushList();
    blocks.push(
      <p key={`p-${blockKey++}`} style={{ margin: '6px 0', lineHeight: 1.65 }}>
        {renderInline(line, onNotify)}
      </p>
    );
  }
  flushList();
  return blocks;
}

export const DeliverableViewer: React.FC<Props> = ({
  answer,
  task,
  intentGoal,
  reportPath,
  reportUrl,
  compact = false,
  onOpenFull,
  onNotify,
}) => {
  const linkTarget = reportPath || reportUrl || '';

  async function copyText(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text);
      onNotify?.('已复制到剪贴板', label, 'success');
    } catch (e) {
      onNotify?.('复制失败', String(e), 'error');
    }
  }

  return (
    <div
      style={{
        flexShrink: 0,
        minWidth: 0,
        display: 'flex',
        flexDirection: 'column',
        borderRadius: tokens.borderRadiusMedium,
        border: `1.5px solid ${tokens.colorPaletteGreenBorder2}`,
        backgroundColor: tokens.colorNeutralBackground1,
        boxShadow: compact ? tokens.shadow2 : tokens.shadow4,
      }}
    >
      {/* Header */}
      <div
        style={{
          padding: compact ? '10px 12px' : '14px 20px',
          borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
          backgroundColor: tokens.colorNeutralBackground2,
          borderTopLeftRadius: tokens.borderRadiusMedium,
          borderTopRightRadius: tokens.borderRadiusMedium,
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 8,
          flexWrap: 'wrap',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
          <DocumentText20Regular style={{ color: tokens.colorPaletteGreenForeground1, flexShrink: 0 }} />
          {compact ? (
            <Body1 style={{ fontWeight: 600, color: tokens.colorPaletteGreenForeground1, whiteSpace: 'nowrap' }}>
              任务交付结果
            </Body1>
          ) : (
            <Subtitle2 style={{ color: tokens.colorPaletteGreenForeground1 }}>任务交付文档</Subtitle2>
          )}
          <Badge appearance="tint" color="success" size="small" style={{ whiteSpace: 'nowrap', flexShrink: 0 }}>
            已归档
          </Badge>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 4, flexWrap: 'wrap' }}>
          <Tooltip content="复制全文内容" relationship="label">
            <Button
              size="small"
              appearance="subtle"
              icon={<Copy16Regular />}
              onClick={() => copyText(answer, '交付报告正文')}
            >
              {compact ? '' : '复制正文'}
            </Button>
          </Tooltip>
          {compact && onOpenFull && (
            <Button
              size="small"
              appearance="subtle"
              icon={<FullScreenMaximize16Regular />}
              onClick={onOpenFull}
            >
              展开阅读
            </Button>
          )}
          {linkTarget && (
            <Button
              size="small"
              appearance="primary"
              icon={<Open16Regular />}
              onClick={() => openExternalLink(linkTarget, onNotify)}
            >
              浏览器打开文档
            </Button>
          )}
        </div>
      </div>

      {/* Optional metadata strip in full-pane mode */}
      {!compact && (task || intentGoal) && (
        <div
          style={{
            padding: '10px 20px',
            borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
            backgroundColor: tokens.colorNeutralBackground2,
            display: 'flex',
            flexDirection: 'column',
            gap: 4,
          }}
        >
          {task && (
            <Caption1 style={{ color: tokens.colorNeutralForeground2 }}>
              <strong>用户指令：</strong>
              {task}
            </Caption1>
          )}
          {intentGoal && (
            <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
              <strong>意图目标：</strong>
              {intentGoal}
            </Caption1>
          )}
        </div>
      )}

      {/* Markdown Body */}
      <div
        style={{
          padding: compact ? '12px 14px' : '18px 24px',
          fontSize: compact ? 13 : 14,
          color: tokens.colorNeutralForeground1,
          wordBreak: 'break-word',
          overflowWrap: 'anywhere',
          userSelect: 'text',
          ...(compact ? { maxHeight: 320, overflowY: 'auto' } : {}),
        }}
      >
        {renderMarkdownBlocks(answer, onNotify)}
      </div>

      {/* Prominent Final Document Link Footer */}
      {reportUrl && (
        <div
          style={{
            padding: compact ? '10px 12px' : '12px 20px',
            borderTop: `1px solid ${tokens.colorNeutralStroke2}`,
            backgroundColor: tokens.colorBrandBackground2,
            borderBottomLeftRadius: tokens.borderRadiusMedium,
            borderBottomRightRadius: tokens.borderRadiusMedium,
            display: 'flex',
            flexDirection: 'column',
            gap: 6,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
              <Link16Regular style={{ color: tokens.colorBrandForeground2, flexShrink: 0 }} />
              <Caption1 style={{ fontWeight: 600, color: tokens.colorBrandForeground2 }}>
                完整交付文档链接（点击直接打开）
              </Caption1>
            </div>
            <div style={{ display: 'flex', gap: 4 }}>
              <Button
                size="small"
                appearance="subtle"
                icon={<Copy16Regular />}
                onClick={() => copyText(reportUrl, '文档链接')}
              >
                复制链接
              </Button>
              {reportPath && (
                <Button
                  size="small"
                  appearance="subtle"
                  icon={<FolderOpen16Regular />}
                  onClick={() => revealLocalFile(reportPath, onNotify)}
                >
                  打开目录
                </Button>
              )}
            </div>
          </div>

          <Link
            href={reportUrl}
            onClick={(e) => {
              e.preventDefault();
              openExternalLink(linkTarget, onNotify);
            }}
            style={{
              fontFamily: 'Consolas, monospace',
              fontSize: 12,
              wordBreak: 'break-all',
              lineHeight: 1.45,
            }}
          >
            {reportUrl}
          </Link>
        </div>
      )}
    </div>
  );
};
