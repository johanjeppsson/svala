//! Kodi-style NFO reader (tvshow.nfo, episodedetails, movie).

use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Nfo {
    pub root: String,
    pub title: Option<String>,
    pub plot: Option<String>,
    pub year: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    /// Provider ids, e.g. {"tvdb": "111111", "imdb": "tt0000001"}.
    pub ids: BTreeMap<String, String>,
}

pub fn read(path: &Path) -> Option<Nfo> {
    let bytes = std::fs::read(path).ok()?;
    parse(&String::from_utf8_lossy(&bytes))
}

pub fn parse(text: &str) -> Option<Nfo> {
    let text = text.trim_start_matches('\u{feff}');
    match roxmltree::Document::parse(text) {
        Ok(doc) => Some(from_doc(&doc)),
        Err(_) => {
            // Kodi allows trailing junk (e.g. a scraper URL) after the XML. Cut it off and retry.
            for root in ["tvshow", "episodedetails", "movie"] {
                let close = format!("</{root}>");
                if let Some(pos) = text.rfind(&close) {
                    let trimmed = &text[..pos + close.len()];
                    if let Ok(doc) = roxmltree::Document::parse(trimmed) {
                        return Some(from_doc(&doc));
                    }
                }
            }
            None
        }
    }
}

fn from_doc(doc: &roxmltree::Document) -> Nfo {
    let root = doc.root_element();
    let mut nfo = Nfo {
        root: root.tag_name().name().to_owned(),
        ..Default::default()
    };
    for child in root.children().filter(|n| n.is_element()) {
        let text = child.text().map(str::trim).filter(|t| !t.is_empty());
        let Some(text) = text else { continue };
        match child.tag_name().name() {
            "title" => nfo.title = Some(text.to_owned()),
            "plot" => nfo.plot = Some(text.to_owned()),
            "year" => nfo.year = text.parse().ok(),
            "premiered" | "aired" if nfo.year.is_none() => {
                nfo.year = text.get(..4).and_then(|y| y.parse().ok())
            }
            "season" => nfo.season = text.parse().ok(),
            "episode" => nfo.episode = text.parse().ok(),
            "uniqueid" => {
                let kind = child
                    .attribute("type")
                    .unwrap_or("unknown")
                    .to_ascii_lowercase();
                nfo.ids.entry(kind).or_insert_with(|| text.to_owned());
            }
            "imdbid" | "imdb_id" => {
                nfo.ids
                    .entry("imdb".into())
                    .or_insert_with(|| text.to_owned());
            }
            "tmdbid" => {
                nfo.ids
                    .entry("tmdb".into())
                    .or_insert_with(|| text.to_owned());
            }
            "tvdbid" => {
                nfo.ids
                    .entry("tvdb".into())
                    .or_insert_with(|| text.to_owned());
            }
            _ => {}
        }
    }
    nfo
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tvshow_with_trailing_url() {
        let n = parse(
            r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>
<tvshow>
  <title>Some Show</title>
  <plot>Things happen &amp; more.</plot>
  <premiered>2021-01-15</premiered>
  <uniqueid type="tvdb" default="true">111111</uniqueid>
  <uniqueid type="imdb">tt0000001</uniqueid>
</tvshow>
https://www.thetvdb.com/?tab=series&id=111111"#,
        )
        .unwrap();
        assert_eq!(n.root, "tvshow");
        assert_eq!(n.title.as_deref(), Some("Some Show"));
        assert_eq!(n.plot.as_deref(), Some("Things happen & more."));
        assert_eq!(n.year, Some(2021));
        assert_eq!(n.ids["tvdb"], "111111");
        assert_eq!(n.ids["imdb"], "tt0000001");
    }

    #[test]
    fn parses_episode() {
        let n = parse("<episodedetails><title>Pilot</title><season>1</season><episode>2</episode></episodedetails>").unwrap();
        assert_eq!((n.season, n.episode), (Some(1), Some(2)));
    }
}
