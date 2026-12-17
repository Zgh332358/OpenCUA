import React, { useState } from 'react';
import {
  Badge,
  Body1,
  Button,
  Caption1,
  Card,
  Divider,
  DrawerBody,
  DrawerHeader,
  DrawerHeaderTitle,
  Field,
  Input,
  OverlayDrawer,
  Tab,
  TabList,
  tokens,
} from '@fluentui/react-components';
import {
  CursorClick20Regular,
  Dismiss24Regular,
  Keyboard20Regular,
  ScanText20Regular,
  TreeDeciduous20Regular,
} from '@fluentui/react-icons';
import { ObserveDto } from '../types';

interface Props {
  open: boolean;
  onClose: () => void;
  obs: ObserveDto | null;
  activeTab: 'uia' | 'ocr' | 'manual';
  onTabChange: (tab: 'uia' | 'ocr' | 'manual') => void;
  onHoverElement: (id: number | null) => void;
  onManualAct: (action: Record<string, unknown>) => void;
}

export const InspectorDrawer: React.FC<Props> = ({
  open,
  onClose,
  obs,
  activeTab,
  onTabChange,
  onHoverElement,
  onManualAct,
}) => {
  const [textInput, setTextInput] = useState('');
  const [keyInput, setKeyInput] = useState('');

  return (
    <OverlayDrawer
      open={open}
      position="end"
      size="medium"
      onOpenChange={(_, { open: next }) => {
        if (!next) {
          onHoverElement(null);
          onClose();
        }
      }}
    >
      <DrawerHeader>
        <DrawerHeaderTitle
          action={
            <Button
              appearance="subtle"
              aria-label="关闭检查器"
              icon={<Dismiss24Regular />}
              onClick={() => {
                onHoverElement(null);
                onClose();
              }}
            />
          }
        >
          界面检查器
        </DrawerHeaderTitle>
      </DrawerHeader>

      <div style={{ padding: '0 20px', borderBottom: `1px solid ${tokens.colorNeutralStroke2}` }}>
        <TabList
          size="small"
          selectedValue={activeTab}
          onTabSelect={(_, d) => onTabChange(d.value as 'uia' | 'ocr' | 'manual')}
        >
          <Tab value="uia" icon={<TreeDeciduous20Regular />}>
            UIA 控件 ({obs?.elements.length ?? 0})
          </Tab>
          <Tab value="ocr" icon={<ScanText20Regular />}>
            OCR 文字 ({obs?.ocr_lines.length ?? 0})
          </Tab>
          <Tab value="manual" icon={<Keyboard20Regular />}>
            手动调试
          </Tab>
        </TabList>
      </div>

      <DrawerBody style={{ paddingTop: 14, display: 'flex', flexDirection: 'column', gap: 8 }}>
        {activeTab === 'uia' && (
          <>
            {!obs || obs.elements.length === 0 ? (
              <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                暂无 UIA 控件，请先点击「采屏」获取当前画面。
              </Caption1>
            ) : (
              obs.elements.map((el) => (
                <Card
                  key={el.id}
                  appearance="outline"
                  onMouseEnter={() => onHoverElement(el.id)}
                  onMouseLeave={() => onHoverElement(null)}
                  style={{
                    padding: '8px 12px',
                    flexDirection: 'row',
                    alignItems: 'center',
                    justifyContent: 'space-between',
                    gap: 8,
                  }}
                >
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                      <Badge appearance="tint" color="brand" size="small">
                        #{el.id}
                      </Badge>
                      <Badge appearance="outline" size="small">
                        {el.control_type}
                      </Badge>
                      <Body1 truncate wrap={false} style={{ fontSize: 12.5 }}>
                        {el.name || el.automation_id || '(未命名控件)'}
                      </Body1>
                    </div>
                    <Caption1 style={{ color: tokens.colorNeutralForeground3, fontFamily: 'Consolas, monospace' }}>
                      rect: [{el.rect.join(', ')}]{el.value ? ` · val: ${el.value}` : ''}
                    </Caption1>
                  </div>
                  <Button
                    size="small"
                    appearance="secondary"
                    icon={<CursorClick20Regular />}
                    onClick={() => onManualAct({ type: 'element_press', id: el.id })}
                  >
                    触发
                  </Button>
                </Card>
              ))
            )}
          </>
        )}

        {activeTab === 'ocr' && (
          <>
            {!obs || obs.ocr_lines.length === 0 ? (
              <Caption1 style={{ color: tokens.colorNeutralForeground3 }}>
                暂无 OCR 识别结果（可在设置中开启 WinRT OCR 后重新采屏）。
              </Caption1>
            ) : (
              obs.ocr_lines.map((line, idx) => {
                const cx = Math.round(line.rect[0] + line.rect[2] / 2);
                const cy = Math.round(line.rect[1] + line.rect[3] / 2);
                return (
                  <Card
                    key={idx}
                    appearance="outline"
                    style={{
                      padding: '8px 12px',
                      flexDirection: 'row',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 8,
                    }}
                  >
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <Body1 truncate wrap={false} style={{ fontSize: 12.5 }}>
                        {line.text}
                      </Body1>
                      <Caption1 style={{ color: tokens.colorNeutralForeground3, fontFamily: 'Consolas, monospace' }}>
                        center: ({cx}, {cy})
                      </Caption1>
                    </div>
                    <Button
                      size="small"
                      appearance="secondary"
                      onClick={() =>
                        onManualAct({ type: 'click', x: cx, y: cy, button: 'left', double: false })
                      }
                    >
                      点击中心
                    </Button>
                  </Card>
                );
              })
            )}
          </>
        )}

        {activeTab === 'manual' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            <Field label="发送文本（中文或长文本自动走剪贴板高速注入）">
              <div style={{ display: 'flex', gap: 8 }}>
                <Input
                  style={{ flex: 1 }}
                  value={textInput}
                  onChange={(_, d) => setTextInput(d.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && textInput) {
                      onManualAct({ type: 'type', text: textInput });
                      setTextInput('');
                    }
                  }}
                  placeholder="输入要键入的文字..."
                />
                <Button
                  appearance="primary"
                  onClick={() => {
                    if (textInput) {
                      onManualAct({ type: 'type', text: textInput });
                      setTextInput('');
                    }
                  }}
                >
                  输入
                </Button>
              </div>
            </Field>

            <Divider />

            <Field label="发送快捷键组合（如 ctrl+c、alt+tab、enter）">
              <div style={{ display: 'flex', gap: 8 }}>
                <Input
                  style={{ flex: 1 }}
                  value={keyInput}
                  onChange={(_, d) => setKeyInput(d.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && keyInput) {
                      onManualAct({ type: 'press', keys: keyInput });
                      setKeyInput('');
                    }
                  }}
                  placeholder="ctrl+v / enter"
                />
                <Button
                  appearance="secondary"
                  onClick={() => {
                    if (keyInput) {
                      onManualAct({ type: 'press', keys: keyInput });
                      setKeyInput('');
                    }
                  }}
                >
                  发送
                </Button>
              </div>
            </Field>
          </div>
        )}
      </DrawerBody>
    </OverlayDrawer>
  );
};
