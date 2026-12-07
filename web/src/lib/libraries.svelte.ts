// The libraries the signed-in user can see, for navigation.
import { all, client, type S } from './api/client';

export const libraries = $state<{ list: S['Library'][] }>({ list: [] });

export async function loadLibraries() {
  try {
    libraries.list = await all((offset) => client.GET('/api/v1/libraries', { params: { query: { offset, limit: 500 } } }));
  } catch {
    libraries.list = [];
  }
}
