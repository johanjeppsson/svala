// Typed API client generated from docs/openapi.json, plus the app's error handling:
// - 401 `unauthorized` → back to the profile picker
// - 403 `elevation_required` → ask for the admin password, then retry once
import createClient from 'openapi-fetch';
import type { components, paths } from './schema';
import { requestUnlock } from '../unlock.svelte';
import { session } from '../session.svelte';

export type S = components['schemas'];

export const client = createClient<paths>({ baseUrl: '', credentials: 'same-origin' });

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
    readonly code: string | undefined,
  ) {
    super(message);
  }
}

type Result<T> = { data?: T; error?: unknown; response: Response };

export async function api<T>(request: () => Promise<Result<T>>, retried = false): Promise<T> {
  const r = await request();
  if (r.response.ok) return r.data as T;
  const p = (r.error ?? {}) as Partial<S['Problem']>;
  if (r.response.status === 401 && p.code === 'unauthorized') session.signedOut();
  if (p.code === 'elevation_required' && !retried && (await requestUnlock())) return api(request, true);
  throw new ApiError(p.detail ?? `${r.response.status} ${r.response.statusText}`, r.response.status, p.code);
}

/** Every page of a list endpoint. */
export async function all<T>(page: (offset: number) => Promise<Result<{ items: T[]; total: number }>>): Promise<T[]> {
  const out: T[] = [];
  for (;;) {
    const p = await api(() => page(out.length));
    out.push(...p.items);
    if (!p.items.length || out.length >= p.total) return out;
  }
}

export const errorMessage = (e: unknown) => (e instanceof Error ? e.message : String(e));
