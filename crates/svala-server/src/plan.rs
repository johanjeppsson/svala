//! Playback planner: a pure function from (media, client capabilities) to a plan with reasons.

use serde::{Deserialize, Serialize};

use crate::probe::{AudioStream, MediaInfo};

/// What a client can play. The server uses this to decide how to deliver media.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[schema(as = ClientCapabilities)]
pub struct ClientCaps {
    /// Client name, used in explanations (e.g. "Chrome").
    #[schema(example = "Chrome")]
    pub name: String,
    /// Playable containers: `mp4`, `mkv`, `webm`, `mov`, `mpegts`, `avi`.
    #[schema(example = json!(["mp4", "webm"]))]
    pub containers: Vec<String>,
    /// Decodable video codecs. ffmpeg codec names, with a `_10bit` suffix for 10-bit support:
    /// `h264`, `h264_10bit`, `hevc`, `hevc_10bit`, `vp9`, `av1`, `av1_10bit`, `mpeg4`.
    #[serde(rename = "video_codecs")]
    #[schema(example = json!(["h264", "vp9", "av1"]))]
    pub video: Vec<String>,
    /// Decodable audio codecs (ffmpeg names): `aac`, `mp3`, `opus`, `flac`, `vorbis`, `ac3`, `eac3`, `dts`, `truehd`.
    #[serde(rename = "audio_codecs")]
    #[schema(example = json!(["aac", "mp3", "opus", "flac"]))]
    pub audio: Vec<String>,
    /// Whether the client can switch between audio tracks inside one file.
    /// Browsers generally can't, so choosing a non-default track then requires a remux.
    #[serde(default)]
    pub audio_track_switching: bool,
}

/// How an item is delivered, from cheapest to most expensive.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
#[schema(as = PlaybackMode)]
pub enum Mode {
    DirectPlay,
    Remux,
    AudioTranscode,
    FullTranscode,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::DirectPlay => "Direct play",
            Mode::Remux => "Remux (no re-encoding)",
            Mode::AudioTranscode => "Audio-only transcode",
            Mode::FullTranscode => "Full transcode",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub mode: Mode,
    pub video_copy: bool,
    pub audio_copy: bool,
    /// ffprobe stream index of the audio track to play.
    pub audio_index: Option<u32>,
    /// Human-readable explanation, one line per decision.
    pub reasons: Vec<String>,
    /// Short reason for the chosen mode (the first blocking issue), for reports.
    pub cause: String,
}

/// Codecs we can put into fragmented MP4 without re-encoding.
const MP4_SAFE_AUDIO: &[&str] = &["aac", "mp3", "opus", "flac", "ac3", "eac3", "alac"];
const MP4_SAFE_VIDEO: &[&str] = &["h264", "hevc", "av1", "vp9", "mpeg4"];

pub fn pretty_codec(c: &str) -> String {
    match c {
        "h264" => "H.264".into(),
        "hevc" => "HEVC".into(),
        "eac3" => "E-AC-3".into(),
        "ac3" => "AC-3".into(),
        "truehd" => "TrueHD".into(),
        "mpeg4" => "MPEG-4 Part 2 (XviD/DivX)".into(),
        other => other.to_uppercase(),
    }
}

fn describe_audio(a: &AudioStream) -> String {
    let ch = match a.channels {
        1 => "mono".to_owned(),
        2 => "stereo".to_owned(),
        6 => "5.1".to_owned(),
        8 => "7.1".to_owned(),
        n => format!("{n}ch"),
    };
    let lang = a
        .language
        .as_deref()
        .map(|l| format!(" [{l}]"))
        .unwrap_or_default();
    format!("{} {ch}{lang}", pretty_codec(&a.codec))
}

pub fn default_audio(media: &MediaInfo) -> Option<&AudioStream> {
    media
        .audio
        .iter()
        .find(|a| a.default)
        .or(media.audio.first())
}

pub fn plan(media: &MediaInfo, caps: &ClientCaps, audio_index: Option<u32>) -> Plan {
    let has = |list: &[String], k: &str| list.iter().any(|x| x == k);
    let mut reasons = Vec::new();
    let mut causes: Vec<(Mode, String)> = Vec::new();

    // --- Video
    let video_ok = match &media.video {
        Some(v) => {
            let key = v.cap_key();
            let name = format!(
                "{}{} {}p",
                pretty_codec(&v.codec),
                if v.bit_depth() > 8 {
                    format!(" {}-bit", v.bit_depth())
                } else {
                    String::new()
                },
                v.height
            );
            if has(&caps.video, &key) {
                reasons.push(format!(
                    "Video {name}: supported by {}, copied as-is.",
                    caps.name
                ));
                true
            } else {
                let depth = if v.bit_depth() > 8 {
                    format!(" {}-bit", v.bit_depth())
                } else {
                    String::new()
                };
                let why = format!(
                    "Video {}{depth} is not supported by {}",
                    pretty_codec(&v.codec),
                    caps.name
                );
                reasons.push(format!("{why} → re-encoding to H.264."));
                causes.push((Mode::FullTranscode, why));
                false
            }
        }
        None => {
            reasons.push("No video stream.".into());
            true
        }
    };

    // --- Audio
    let default = default_audio(media);
    let chosen = audio_index
        .and_then(|i| media.audio.iter().find(|a| a.index == i))
        .or(default);
    let mut audio_ok = true;
    let mut needs_track_remux = false;
    if let Some(a) = chosen {
        let desc = describe_audio(a);
        if has(&caps.audio, &a.codec) {
            reasons.push(format!("Audio {desc}: supported, copied as-is."));
        } else {
            audio_ok = false;
            let ch = match a.channels {
                1 => "mono".into(),
                2 => "stereo".into(),
                6 => "5.1".into(),
                8 => "7.1".into(),
                n => format!("{n}ch"),
            };
            let why = format!(
                "Audio {} {ch} is not supported by {}",
                pretty_codec(&a.codec),
                caps.name
            );
            reasons.push(format!(
                "{why} → converting audio to AAC stereo; video untouched."
            ));
            causes.push((Mode::AudioTranscode, why));
        }
        if !caps.audio_track_switching && default.map(|d| d.index) != Some(a.index) {
            needs_track_remux = true;
            let why = format!("{} can't switch audio tracks inside a file", caps.name);
            reasons.push(format!("{why} → selecting track {} server-side.", a.index));
            causes.push((Mode::Remux, why));
        }
    } else {
        reasons.push("No audio stream.".into());
    }

    // --- Container
    let container_ok = has(&caps.containers, &media.container);
    if container_ok {
        reasons.push(format!(
            "Container {}: supported.",
            media.container.to_uppercase()
        ));
    } else {
        let why = format!(
            "Container {} is not supported by {}",
            media.container.to_uppercase(),
            caps.name
        );
        reasons.push(format!("{why} → repackaging into MP4 without re-encoding."));
        causes.push((Mode::Remux, why));
    }

    // Copied streams must also fit the MP4 output we remux into.
    let video_copy = video_ok
        && media
            .video
            .as_ref()
            .is_none_or(|v| MP4_SAFE_VIDEO.contains(&v.codec.as_str()));
    if video_ok && !video_copy && !(container_ok && !needs_track_remux && audio_ok) {
        let why = "Video codec can't be carried in MP4".to_owned();
        reasons.push(format!("{why} → re-encoding to H.264."));
        causes.push((Mode::FullTranscode, why));
    }
    let audio_copy = audio_ok && chosen.is_none_or(|a| MP4_SAFE_AUDIO.contains(&a.codec.as_str()));

    let direct = video_ok && audio_ok && container_ok && !needs_track_remux;
    let mode = if direct {
        Mode::DirectPlay
    } else if !video_copy {
        Mode::FullTranscode
    } else if !audio_copy {
        Mode::AudioTranscode
    } else {
        Mode::Remux
    };
    let cause = causes
        .iter()
        .find(|(m, _)| *m == mode)
        .or(causes.first())
        .map(|(_, w)| w.clone())
        .unwrap_or_else(|| "Everything supported".into());
    reasons.insert(0, format!("{}: {cause}.", mode.label()));

    Plan {
        mode,
        video_copy: video_copy || direct,
        audio_copy: audio_copy || direct,
        audio_index: chosen.map(|a| a.index),
        reasons,
        cause,
    }
}

/// Built-in profiles for dry-run reports. Real clients report their own capabilities.
pub fn builtin_profile(name: &str) -> Option<ClientCaps> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    Some(match name {
        "chrome" => ClientCaps {
            name: "Chrome (desktop, no HEVC)".into(),
            containers: s(&["mp4", "webm"]),
            video: s(&["h264", "vp9", "av1"]),
            audio: s(&["aac", "mp3", "opus", "flac", "vorbis"]),
            audio_track_switching: false,
        },
        "android-tv" => ClientCaps {
            name: "Android TV (Media3, typical)".into(),
            containers: s(&["mp4", "mkv", "webm", "mpegts", "mov"]),
            video: s(&["h264", "hevc", "hevc_10bit", "vp9", "av1", "mpeg4"]),
            audio: s(&["aac", "mp3", "opus", "flac", "vorbis", "ac3", "eac3"]),
            audio_track_switching: true,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::VideoStream;

    fn media(container: &str, vcodec: &str, pix: &str, acodec: &str) -> MediaInfo {
        MediaInfo {
            container: container.into(),
            duration: Some(100.0),
            video: Some(VideoStream {
                index: 0,
                codec: vcodec.into(),
                pix_fmt: Some(pix.into()),
                width: 1920,
                height: 1080,
            }),
            audio: vec![AudioStream {
                index: 1,
                codec: acodec.into(),
                channels: 6,
                language: None,
                title: None,
                default: true,
            }],
            subtitles: vec![],
        }
    }

    #[test]
    fn direct_play() {
        let p = plan(
            &media("mp4", "h264", "yuv420p", "aac"),
            &builtin_profile("chrome").unwrap(),
            None,
        );
        assert_eq!(p.mode, Mode::DirectPlay);
    }

    #[test]
    fn mkv_is_remuxed() {
        let p = plan(
            &media("mkv", "h264", "yuv420p", "aac"),
            &builtin_profile("chrome").unwrap(),
            None,
        );
        assert_eq!(p.mode, Mode::Remux);
        assert!(p.cause.contains("Container MKV"));
    }

    #[test]
    fn eac3_only_transcodes_audio() {
        let p = plan(
            &media("mkv", "h264", "yuv420p", "eac3"),
            &builtin_profile("chrome").unwrap(),
            None,
        );
        assert_eq!(p.mode, Mode::AudioTranscode);
        assert!(p.video_copy && !p.audio_copy);
        assert!(p.cause.contains("E-AC-3 5.1"));
    }

    #[test]
    fn hevc10_full_transcode_in_chrome_direct_on_tv() {
        let m = media("mkv", "hevc", "yuv420p10le", "eac3");
        assert_eq!(
            plan(&m, &builtin_profile("chrome").unwrap(), None).mode,
            Mode::FullTranscode
        );
        assert_eq!(
            plan(&m, &builtin_profile("android-tv").unwrap(), None).mode,
            Mode::DirectPlay
        );
    }

    #[test]
    fn non_default_audio_track_needs_remux_in_browser() {
        let mut m = media("mp4", "h264", "yuv420p", "aac");
        m.audio.push(AudioStream {
            index: 2,
            codec: "aac".into(),
            channels: 2,
            language: Some("swe".into()),
            title: None,
            default: false,
        });
        let p = plan(&m, &builtin_profile("chrome").unwrap(), Some(2));
        assert_eq!(p.mode, Mode::Remux);
        assert_eq!(p.audio_index, Some(2));
    }

    #[test]
    fn xvid_avi() {
        let m = media("avi", "mpeg4", "yuv420p", "mp3");
        // Android TV decodes MPEG-4 Part 2 but not the AVI container → remux into MP4.
        assert_eq!(
            plan(&m, &builtin_profile("android-tv").unwrap(), None).mode,
            Mode::Remux
        );
        assert_eq!(
            plan(&m, &builtin_profile("chrome").unwrap(), None).mode,
            Mode::FullTranscode
        );
    }
}
