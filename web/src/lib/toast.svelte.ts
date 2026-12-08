export type ToastAction = { label: string; run: () => void };
export type Toast = { id: number; text: string; kind: 'ok' | 'error'; action?: ToastAction };
export const toasts = $state<Toast[]>([]);
let next = 1;

function dismiss(id: number) {
  const i = toasts.findIndex((t) => t.id === id);
  if (i >= 0) toasts.splice(i, 1);
}

/** Shows a message for a few seconds, optionally with a button such as Undo. */
export function toast(text: string, kind: Toast['kind'] = 'ok', action?: ToastAction) {
  const id = next++;
  toasts.push({ id, text, kind, action: action && { label: action.label, run: () => (dismiss(id), action.run()) } });
  setTimeout(() => dismiss(id), kind === 'error' ? 7000 : action ? 6000 : 3500);
}
