//! Filename and folder-name parsing for when no NFO is available.

use std::sync::LazyLock;

use regex::Regex;

static SXE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bS(\d{1,2})[ ._-]?E(\d{1,3})").unwrap());
static NXN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,2})x(\d{2,3})\b").unwrap());
static SEASON_ONLY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bS(\d{1,2})\b").unwrap());
static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[ ._(\[]((?:19|20)\d{2})(?:[)\] ._]|$)").unwrap());
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[ ._\[(-](?:\d{3,4}p|web-?dl|webrip|bluray|bdrip|hdtv|x26[45]|h\.?26[45]|hevc|dvdrip|imdbid-tt\d+|tvdbid-\d+)\b.*$").unwrap()
});

/// Season/episode numbers from a filename such as `Show.S01E02.1080p.mkv` or `Show 1x02.mkv`.
pub fn season_episode(name: &str) -> Option<(i64, i64)> {
    let c = SXE.captures(name).or_else(|| NXN.captures(name))?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

/// Human title and optional year from a folder or file stem,
/// e.g. `Some Show (2021)` → ("Some Show", 2021), `Some.Show.S01.720p.BluRay` → ("Some Show", None).
pub fn title_year(raw: &str) -> (String, Option<i64>) {
    let mut s = raw.to_owned();
    // Strip bracketed ids like [imdbid-tt123] or [tag].
    s = Regex::new(r"\[[^\]]*\]")
        .unwrap()
        .replace_all(&s, " ")
        .into_owned();
    let mut cut = s.len();
    for re in [&*SXE, &*SEASON_ONLY, &*NOISE] {
        if let Some(m) = re.find(&s) {
            cut = cut.min(m.start());
        }
    }
    let mut year = None;
    if let Some(c) = YEAR.captures(&s[..cut]) {
        // Only treat it as a year if there is a title before it ("1999 (2020)" keeps "1999").
        let m = c.get(1).unwrap();
        if m.start() > 0 {
            year = c[1].parse().ok();
            cut = cut.min(c.get(0).unwrap().start());
        }
    }
    let title = s[..cut]
        .replace(['.', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| c == '-' || c == '(' || c.is_whitespace())
        .to_owned();
    (
        if title.is_empty() {
            raw.to_owned()
        } else {
            title
        },
        year,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episodes() {
        assert_eq!(season_episode("Show.S01E02.1080p.mkv"), Some((1, 2)));
        assert_eq!(season_episode("Show - s3e104 - Title.mkv"), Some((3, 104)));
        assert_eq!(season_episode("Show 2x05.avi"), Some((2, 5)));
        assert_eq!(season_episode("Movie 1080p.mkv"), None);
    }

    #[test]
    fn titles() {
        assert_eq!(
            title_year("Made Up Show (2021)"),
            ("Made Up Show".into(), Some(2021))
        );
        assert_eq!(
            title_year("Fake.Series.Name.S01.720p.BluRay.X264-GROUP[tag]"),
            ("Fake Series Name".into(), None)
        );
        assert_eq!(title_year("1999 (2020)"), ("1999".into(), Some(2020)));
        assert_eq!(
            title_year("1999.2020.1080p.BluRay.H264.AAC-GROUP"),
            ("1999".into(), Some(2020))
        );
        assert_eq!(
            title_year("Some Film (2012) [imdbid-tt0000002]"),
            ("Some Film".into(), Some(2012))
        );
        assert_eq!(title_year("Plainname"), ("Plainname".into(), None));
    }
}
