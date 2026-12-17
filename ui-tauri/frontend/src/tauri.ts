declare global {
  interface Window {
    __TAURI__?: {
      core: {
        invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
      };
      event: {
        listen: <T = unknown>(
          event: string,
          handler: (ev: { payload: T }) => void
        ) => Promise<() => void>;
      };
    };
  }
}

export async function invoke<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!window.__TAURI__?.core?.invoke) {
    throw new Error('Tauri runtime not available');
  }
  return window.__TAURI__.core.invoke<T>(cmd, args);
}

export async function listen<T = unknown>(
  event: string,
  handler: (payload: T) => void
): Promise<() => void> {
  if (!window.__TAURI__?.event?.listen) {
    return () => {};
  }
  return window.__TAURI__.event.listen<T>(event, (ev) => handler(ev.payload));
}
