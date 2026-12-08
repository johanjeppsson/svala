// Minimal history-API router. Internal <a href="/..."> links are intercepted globally.
export const route = $state({ path: location.pathname, search: location.search });

function sync() {
  route.path = location.pathname;
  route.search = location.search;
}

// Scroll positions per history entry, so Back returns to where you were. Pages show cached
// content at once (see cache.ts), so the position can usually be restored on the next frame.
history.scrollRestoration = 'manual';
const positions = new Map<string, number>();
const newKey = () => Math.random().toString(36).slice(2);
let key: string = history.state?.key ?? newKey();
history.replaceState({ ...history.state, key }, '');

let saving = false;
addEventListener('scroll', () => {
  if (saving) return;
  saving = true;
  requestAnimationFrame(() => {
    positions.set(key, scrollY);
    saving = false;
  });
});

/** Scrolls to `y` once the page is tall enough (content may still be rendering), for up to ~1 s. */
function restore(y: number) {
  let frames = 0;
  const step = () => {
    if (document.documentElement.scrollHeight - innerHeight >= y || ++frames > 60) scrollTo(0, y);
    else requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}

export function navigate(to: string, replace = false) {
  if (to === location.pathname + location.search) return;
  positions.set(key, scrollY);
  if (!replace) key = newKey();
  history[replace ? 'replaceState' : 'pushState']({ key }, '', to);
  sync();
  window.scrollTo(0, 0);
}

/** Params if `pattern` (e.g. `/series/:id`) matches the current path, else null. */
export function match(pattern: string, path = route.path): Record<string, string> | null {
  const a = pattern.split('/').filter(Boolean);
  const b = path.split('/').filter(Boolean);
  if (a.length !== b.length) return null;
  const params: Record<string, string> = {};
  for (let i = 0; i < a.length; i++) {
    const [p, v] = [a[i]!, b[i]!];
    if (p.startsWith(':')) params[p.slice(1)] = decodeURIComponent(v);
    else if (p !== v) return null;
  }
  return params;
}

addEventListener('popstate', (e) => {
  key = e.state?.key ?? newKey();
  sync();
  restore(positions.get(key) ?? 0);
});
document.addEventListener('click', (e) => {
  const a = (e.target as Element).closest?.('a');
  if (!a || a.target || a.hasAttribute('download') || e.defaultPrevented || e.button !== 0) return;
  if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
  const url = new URL(a.href, location.href);
  if (url.origin !== location.origin || url.pathname.startsWith('/api/')) return;
  e.preventDefault();
  navigate(url.pathname + url.search);
});
