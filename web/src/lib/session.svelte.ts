// Who is signed in. Components read `session.me`; `null` means show the profile picker.
import { api, client, type S } from './api/client';
import { forgetAll } from './cache';

export const session = $state({
  /** Null until the first check, then whether the server needs first-run setup. */
  setupRequired: null as boolean | null,
  me: null as S['Me'] | null,
  signedOut() {
    forgetAll();
    session.me = null;
  },
});

export const isAdmin = () => session.me?.user.role === 'admin';

export async function refreshMe() {
  try {
    const me = await api(() => client.GET('/api/v1/me'));
    // Another profile: nothing cached for the previous one may show.
    if (me.user.id !== session.me?.user.id) forgetAll();
    session.me = me;
  } catch {
    session.me = null;
  }
}

export async function boot() {
  const info = await api(() => client.GET('/api/v1/system/info'));
  session.setupRequired = info.setup_required;
  if (!info.setup_required) await refreshMe();
}

export async function signOut() {
  await client.DELETE('/api/v1/auth/sessions/current');
  forgetAll();
  session.me = null;
}
