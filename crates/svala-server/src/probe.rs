//! ffprobe wrapper producing a compact, typed description of a media file.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MediaInfo {
    /// Container key derived from the file extension: mp4, mkv, webm, avi, ...
    pub container: String,
    pub duration: Option<f64>,
    pub video: Option<VideoStream>,
    pub audio: Vec<AudioStream>,
    pub subtitles: Vec<SubStream>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VideoStream {
    pub index: u32,
    pub codec: String,
    pub pix_fmt: Option<String>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AudioStream {
    pub index: u32,
    pub codec: String,
    pub channels: u32,
    pub language: Option<String>,
    pub title: Option<String>,
    pub default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubStream {
    pub index: u32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub default: bool,
    pub forced: bool,
}

impl VideoStream {
    pub fn bit_depth(&self) -> u32 {
        match self.pix_fmt.as_deref() {
            Some(p) if p.contains("10") => 10,
            Some(p) if p.contains("12") => 12,
            _ => 8,
        }
    }

    /// Capability key, e.g. `h264`, `hevc_10bit`.
    pub fn cap_key(&self) -> String {
        match self.bit_depth() {
            8 => self.codec.clone(),
            d => format!("{}_{}bit", self.codec, d),
        }
    }
}

pub fn container_of(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "m4v" | "mp4" => "mp4".into(),
        "mkv" => "mkv".into(),
        "webm" => "webm".into(),
        "mov" => "mov".into(),
        "ts" | "m2ts" => "mpegts".into(),
        other => other.into(),
    }
}

pub async fn probe(path: &Path) -> Result<MediaInfo> {
    let fut = tokio::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(path)
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(120), fut)
        .await
        .context("ffprobe timed out")??;
    if !out.status.success() {
        bail!(
            "ffprobe failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let json: Value = serde_json::from_slice(&out.stdout)?;
    Ok(parse_probe(&json, container_of(path)))
}

fn tag(s: &Value, key: &str) -> Option<String> {
    s.get("tags")?.get(key)?.as_str().map(str::to_owned)
}

fn disp(s: &Value, key: &str) -> bool {
    s.get("disposition")
        .and_then(|d| d.get(key))
        .and_then(Value::as_i64)
        == Some(1)
}

pub fn parse_probe(json: &Value, container: String) -> MediaInfo {
    let mut info = MediaInfo {
        container,
        duration: json
            .pointer("/format/duration")
            .and_then(Value::as_str)
            .and_then(|d| d.parse().ok()),
        video: None,
        audio: vec![],
        subtitles: vec![],
    };
    let streams = json.get("streams").and_then(Value::as_array);
    for s in streams.into_iter().flatten() {
        let index = s.get("index").and_then(Value::as_u64).unwrap_or(0) as u32;
        let codec = s
            .get("codec_name")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned();
        match s.get("codec_type").and_then(Value::as_str) {
            Some("video") if info.video.is_none() && !disp(s, "attached_pic") => {
                info.video = Some(VideoStream {
                    index,
                    codec,
                    pix_fmt: s.get("pix_fmt").and_then(Value::as_str).map(str::to_owned),
                    width: s.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
                    height: s.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
                })
            }
            Some("audio") => info.audio.push(AudioStream {
                index,
                codec,
                channels: s.get("channels").and_then(Value::as_u64).unwrap_or(2) as u32,
                language: tag(s, "language"),
                title: tag(s, "title"),
                default: disp(s, "default"),
            }),
            Some("subtitle") => info.subtitles.push(SubStream {
                index,
                codec,
                language: tag(s, "language"),
                title: tag(s, "title"),
                default: disp(s, "default"),
                forced: disp(s, "forced"),
            }),
            _ => {}
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_streams() {
        let j: Value = serde_json::from_str(
            r#"{"streams":[
              {"index":0,"codec_type":"video","codec_name":"hevc","pix_fmt":"yuv420p10le","width":1920,"height":1080},
              {"index":1,"codec_type":"audio","codec_name":"eac3","channels":6,"tags":{"language":"eng"},"disposition":{"default":1}},
              {"index":2,"codec_type":"subtitle","codec_name":"subrip","tags":{"language":"swe"}},
              {"index":3,"codec_type":"video","codec_name":"mjpeg","disposition":{"attached_pic":1}}
            ],"format":{"duration":"1234.5"}}"#,
        )
        .unwrap();
        let i = parse_probe(&j, "mkv".into());
        assert_eq!(i.video.as_ref().unwrap().cap_key(), "hevc_10bit");
        assert_eq!(i.audio[0].channels, 6);
        assert!(i.audio[0].default);
        assert_eq!(i.subtitles[0].language.as_deref(), Some("swe"));
        assert_eq!(i.duration, Some(1234.5));
    }
}
