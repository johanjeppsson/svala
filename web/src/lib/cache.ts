// What pages last showed, so going back (or returning to a page) shows it at once while a
// fresh copy loads. In memory only: a reload starts clean.
const store = new Map<string, unknown>();

export function cached<T>(key: string): T | undefined {
  return store.get(key) as T | undefined;
}

export function remember<T>(key: string, value: T): T {
  store.set(key, value);
  return value;
}

/** Forget everything, e.g. when the signed-in profile changes. */
export function forgetAll() {
  store.clear();
}
