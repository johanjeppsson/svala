// What can this browser play? Reported to the server, which decides and explains.
import type { S } from './api/client';

export function detectCaps(): S['ClientCapabilities'] {
  const v = document.createElement('video');
  const can = (t: string) => v.canPlayType(t) !== '' || (!!window.MediaSource && MediaSource.isTypeSupported(t));
  const pick = (o: Record<string, string>) => Object.entries(o).filter(([, t]) => can(t)).map(([k]) => k);
  const ua = navigator.userAgent;
  const name = /Edg\//.test(ua) ? 'Edge' : /Firefox\//.test(ua) ? 'Firefox' : /Chrome\//.test(ua) ? 'Chrome' : /Safari\//.test(ua) ? 'Safari' : 'this browser';
  return {
    name,
    containers: pick({ mp4: 'video/mp4', webm: 'video/webm', mkv: 'video/x-matroska', mov: 'video/quicktime' }),
    video_codecs: pick({
      h264: 'video/mp4; codecs="avc1.640028"',
      h264_10bit: 'video/mp4; codecs="avc1.6e0028"',
      hevc: 'video/mp4; codecs="hvc1.1.6.L120.90"',
      hevc_10bit: 'video/mp4; codecs="hvc1.2.4.L120.90"',
      vp9: 'video/webm; codecs="vp09.00.10.08"',
      av1: 'video/mp4; codecs="av01.0.08M.08"',
      mpeg4: 'video/mp4; codecs="mp4v.20.9"',
    }),
    audio_codecs: pick({
      aac: 'audio/mp4; codecs="mp4a.40.2"',
      mp3: 'audio/mpeg',
      opus: 'audio/mp4; codecs="opus"',
      flac: 'audio/mp4; codecs="flac"',
      vorbis: 'audio/webm; codecs="vorbis"',
      ac3: 'audio/mp4; codecs="ac-3"',
      eac3: 'audio/mp4; codecs="ec-3"',
      dts: 'audio/mp4; codecs="dtsc"',
    }),
    audio_track_switching: false,
  };
}

export const CAPS = detectCaps();
