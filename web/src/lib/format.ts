import type { S } from './api/client';

export function fmtTime(seconds: number | null | undefined) {
  const s = Math.max(0, Math.floor(seconds ?? 0));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), x = s % 60;
  return (h ? `${h}:${String(m).padStart(2, '0')}` : `${m}`) + ':' + String(x).padStart(2, '0');
}

export function videoLabel(v: S['VideoInfo'] | null | undefined) {
  if (!v) return '';
  const codec = ({ h264: 'H.264', hevc: 'HEVC' } as Record<string, string>)[v.codec] ?? v.codec.toUpperCase();
  return `${codec}${v.bit_depth > 8 ? ` ${v.bit_depth}-bit` : ''} ${v.height}p`;
}

export const epCode = (i: { season_number?: number | null; episode_number?: number | null }) =>
  i.season_number != null ? `S${i.season_number}E${i.episode_number ?? '?'}` : '';

export function ago(rfc3339: string | null | undefined) {
  if (!rfc3339) return 'never';
  const s = (Date.now() - Date.parse(rfc3339)) / 1000;
  if (s < 0) return `in ${until(rfc3339)}`;
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  return `${Math.floor(s / 86400)} days ago`;
}

export function until(rfc3339: string) {
  const s = Math.max(0, (Date.parse(rfc3339) - Date.now()) / 1000);
  if (s < 60) return 'less than a minute';
  if (s < 3600) return `${Math.round(s / 60)} min`;
  return `${Math.round(s / 3600)} h`;
}

/** An episode's own name, or null when it only repeats the series name (no real title known). */
export function episodeName(i: { title: string; series_title?: string | null }): string | null {
  const t = i.title.trim();
  return !t || t.toLowerCase() === (i.series_title ?? '').trim().toLowerCase() ? null : t;
}

/** "7+ · Comedy · Family · ★ 7.4": age rating, genres (the first few) and the TMDB rating, or ''. */
export function genresAndRating(x: { genres: string[]; rating?: number | null; age_rating?: string | null }, max = 3): string {
  const parts = [...(x.age_rating ? [x.age_rating] : []), ...x.genres.slice(0, max)];
  if (x.rating) parts.push(`★ ${x.rating.toFixed(1)}`);
  return parts.join(' · ');
}
