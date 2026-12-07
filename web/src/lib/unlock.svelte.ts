// The admin-password dialog is opened from anywhere an admin action needs unlocking.
export const unlock = $state({ open: false, resolve: null as ((ok: boolean) => void) | null });

export function requestUnlock(): Promise<boolean> {
  return new Promise((resolve) => {
    unlock.resolve?.(false);
    unlock.resolve = resolve;
    unlock.open = true;
  });
}

export function finishUnlock(ok: boolean) {
  unlock.open = false;
  unlock.resolve?.(ok);
  unlock.resolve = null;
}
