//! Filename and folder-name parsing for when no NFO is available.

use std::sync::LazyLock;

use regex::Regex;

static SXE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])S(\d{1,2})[ ._-]?E(\d{1,3})").unwrap());
static NXN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])(\d{1,2})x(\d{2,3})(?:$|[^a-z0-9])").unwrap());
static SEASON_ONLY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])S(\d{1,2})(?:$|[^a-z0-9])").unwrap());
static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[ ._(\[]((?:19|20)\d{2})(?:[)\] ._]|$)").unwrap());
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[ ._\[(-](?:\d{3,4}p|web-?dl|webrip|bluray|bdrip|hdtv|x26[45]|h\.?26[45]|hevc|dvdrip|imdbid-tt\d+|tvdbid-\d+|internal|repack|proper|multi(?:sub)?|swedish|swesub|nordic|readnfo|dubbed)(?:$|[^a-z0-9]).*$").unwrap()
});

/// Season/episode numbers from a filename such as `Show.S01E02.1080p.mkv` or `Show 1x02.mkv`.
pub fn season_episode(name: &str) -> Option<(i64, i64)> {
    let c = SXE.captures(name).or_else(|| NXN.captures(name))?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

/// Colons can't be in Windows file names, so "Title: Subtitle" is often saved as
/// "Title_ Subtitle": put them back.
fn colons(s: &str) -> String {
    s.replace("_ ", ": ")
}

/// Season number of a season folder ("Season 1", "Season 01", "S01", "Specials",
/// "Season 2 (5.1)").
pub fn season_folder(name: &str) -> Option<i64> {
    let n = name.trim().to_lowercase();
    if n == "specials" || n == "extras season" {
        return Some(0);
    }
    let rest = n
        .strip_prefix("season")
        .or_else(|| n.strip_prefix('s'))?
        .trim_start_matches([' ', '_', '.', '-']);
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let after = rest[digits.len()..].trim_start();
    if digits.is_empty() || !(after.is_empty() || after.starts_with(['(', '['])) {
        return None;
    }
    digits.parse().ok()
}

/// Human title and optional year from a folder or file stem,
/// e.g. `Some Show (2021)` → ("Some Show", 2021), `Some.Show.S01.720p.BluRay` → ("Some Show", None).
pub fn title_year(raw: &str) -> (String, Option<i64>) {
    let mut s = raw.to_owned();
    // Strip bracketed ids like [imdbid-tt123] or [tag].
    s = Regex::new(r"\[[^\]]*\]|\{[^}]*\}")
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
    let title = colons(&s[..cut])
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

static IDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[\[{](tmdb|imdb|tvdb)(?:id)?[-=](tt\d+|\d+)[\]}]").unwrap());

/// Provider ids written into a folder or file name, Jellyfin-style `[tmdbid-1234]`,
/// `[imdbid-tt0000001]`, `[tvdbid-1234]` or Plex-style `{tmdb-1234}`. These are chosen by whoever
/// named the files, so they're trusted.
pub fn ids(raw: &str) -> std::collections::BTreeMap<String, String> {
    IDS.captures_iter(raw)
        .map(|c| (c[1].to_lowercase(), c[2].to_lowercase()))
        .collect()
}

/// The episode title in a filename like `Show - S01E02 - The Title - 1080p`, if there is one.
pub fn episode_title(stem: &str) -> Option<String> {
    let m = SXE.find(stem).or_else(|| NXN.find(stem))?;
    let rest = &stem[m.end()..];
    let rest = NOISE.find(rest).map_or(rest, |n| &rest[..n.start()]);
    let rest = Regex::new(r"\[[^\]]*\]|\{[^}]*\}")
        .unwrap()
        .replace_all(rest, " ");
    // Multi-episode files (S01E01E02, S01E01-E02) leave the extra number behind.
    let rest = Regex::new(r"(?i)^[-_ .]*E\d{1,3}\b")
        .unwrap()
        .replace(&rest, "");
    let t = colons(&rest)
        .replace(['.', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let t = t.trim_matches(|c: char| c == '-' || c.is_whitespace());
    (t.chars().filter(|c| c.is_alphabetic()).count() >= 2).then(|| t.to_owned())
}

static PART: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[ ._-]*(?:cd|part|pt|disc|disk)[ ._-]*(\d{1,2})$").unwrap());

/// A file stem ending in a part marker (`Film.cd1`, `Film - Part 2`, `Film disc1`): the stem
/// without it, and the part number.
pub fn part(stem: &str) -> Option<(String, i64)> {
    let c = PART.captures(stem)?;
    let n = c[1].parse().ok()?;
    let rest = &stem[..c.get(0)?.start()];
    (!rest.is_empty()).then(|| (rest.to_owned(), n))
}

static SEGMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])S\d{1,2}[ ._-]?E\d{1,3}([a-d])(?:$|[^a-z0-9])").unwrap()
});

/// The segment letter of a split episode (`S03E04a`, `S03E04b`): two short stories that share an
/// episode number but are different episodes.
pub fn segment(stem: &str) -> Option<char> {
    SEGMENT
        .captures(stem)
        .and_then(|c| c[1].chars().next())
        .map(|c| c.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episodes() {
        assert_eq!(season_episode("Show.S01E02.1080p.mkv"), Some((1, 2)));
        assert_eq!(season_episode("Show - s3e104 - Title.mkv"), Some((3, 104)));
        assert_eq!(season_episode("Show 2x05.avi"), Some((2, 5)));
        // Underscores are word characters to regex `\b`, but separators in filenames.
        assert_eq!(season_episode("Some_Show_S02E14_x265_1080p"), Some((2, 14)));
        assert_eq!(season_episode("Some_Show_2x05_720p"), Some((2, 5)));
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
        assert_eq!(
            title_year("Made Up_ The Sequel"),
            ("Made Up: The Sequel".into(), None)
        );
        assert_eq!(
            title_year("Some_Show_S02E14_x265"),
            ("Some Show".into(), None)
        );
        assert_eq!(
            title_year("Some Film (2012) {tmdb-12345}"),
            ("Some Film".into(), Some(2012))
        );
    }

    #[test]
    fn ids_in_names() {
        let got = ids("Some Film (2012) [imdbid-tt0000002] [tmdbid-12345]");
        assert_eq!(got.get("imdb").map(String::as_str), Some("tt0000002"));
        assert_eq!(got.get("tmdb").map(String::as_str), Some("12345"));
        assert_eq!(
            ids("Show (2020) {tvdb-777}")
                .get("tvdb")
                .map(String::as_str),
            Some("777")
        );
        assert!(ids("Plain (2020)").is_empty());
    }

    #[test]
    fn parts_and_segments() {
        assert_eq!(
            part("Some.Film.2009.cd1"),
            Some(("Some.Film.2009".into(), 1))
        );
        assert_eq!(part("Some Film - Part 2"), Some(("Some Film".into(), 2)));
        assert_eq!(part("Some_Film_disc_3"), Some(("Some_Film".into(), 3)));
        assert_eq!(part("Some Film 2"), None);
        assert_eq!(part("cd1"), None);
        assert_eq!(segment("Show.S03E04a.Title.1080p"), Some('a'));
        assert_eq!(segment("Show.S03E04B.Title"), Some('b'));
        assert_eq!(segment("Show.S03E04.Title"), None);
        assert_eq!(segment("Show.S03E04.and.More"), None);
    }

    #[test]
    fn episode_titles() {
        assert_eq!(
            episode_title("Show - S01E02 - The Title - 1080p").as_deref(),
            Some("The Title")
        );
        assert_eq!(
            episode_title("Show.S01E02.The.Title.720p.WEB-DL").as_deref(),
            Some("The Title")
        );
        assert_eq!(
            episode_title("Show - S01E01E02 - Double Bill").as_deref(),
            Some("Double Bill")
        );
        assert_eq!(episode_title("Show.S01E02.1080p.WEB-DL"), None);
        assert_eq!(
            episode_title("Show.S03E02.iNTERNAL.1080p.WEB.h264-GRP"),
            None
        );
        assert_eq!(episode_title("Show.S01E03.SWEDISH.720p"), None);
        assert_eq!(
            episode_title("Show.S05E09.Tants.1080p.WEB-DL").as_deref(),
            Some("Tants")
        );
        assert_eq!(episode_title("Show_S02E14_x265_1080p_BluRay"), None);
        assert_eq!(episode_title("No episode code"), None);
    }
}
