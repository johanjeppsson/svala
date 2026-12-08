//! Several files of one title: other versions (a different cut, quality or just a copy) and
//! parts (a film split over `cd1`, `cd2`). Each title is listed once, as its best version.
//!
//! Files are the same title when they are the same episode (series, season, episode and split
//! segment) or the same movie (TMDB match, or else title and year), in the same library. Within
//! a title, the files of a multi-part set make up one version. The best version is the playable
//! one with the highest resolution, then the biggest; its first file is listed and holds the
//! watch state for all versions. Recomputed after every scan and identification (see
//! `db::refresh_display`).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::Result;
use sqlx::{FromRow, SqlitePool};

use crate::names;

#[derive(Debug, Clone, FromRow)]
pub struct File {
    pub id: i64,
    pub kind: String,
    pub library_id: Option<i64>,
    pub show_id: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub title: String,
    pub year: Option<i64>,
    pub path: String,
    pub size: i64,
    pub height: Option<i64>,
    pub broken: bool,
}

/// Where a file belongs: (`version_of`, `part_of`, `part`), as stored on items.
pub type Place = (Option<i64>, Option<i64>, Option<i64>);

fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Which title a file is. Files that can't be told apart from others (an episode without a
/// number) are their own title.
fn title_key(f: &File) -> String {
    let lib = f.library_id.unwrap_or(0);
    if f.kind == "episode" {
        match (f.show_id, f.episode) {
            (Some(show), Some(ep)) => format!(
                "e{lib}:{show}:{}:{ep}{}",
                f.season.unwrap_or(-1),
                names::segment(&stem(&f.path)).unwrap_or(' ')
            ),
            _ => format!("i{}", f.id),
        }
    } else {
        match f.tmdb_id {
            Some(t) => format!("t{lib}:{t}"),
            None => format!("m{lib}:{}:{}", f.title.to_lowercase(), f.year.unwrap_or(0)),
        }
    }
}

/// Places for every file: groups them by title, then into versions.
pub fn plan(files: &[File]) -> HashMap<i64, Place> {
    let mut titles: BTreeMap<String, Vec<&File>> = BTreeMap::new();
    for f in files {
        titles.entry(title_key(f)).or_default().push(f);
    }
    let mut out = HashMap::new();
    for group in titles.values() {
        // Versions: a movie's multi-part set (same folder and name but for the part marker,
        // at least two different parts), else each file alone.
        let mut sets: BTreeMap<String, Vec<(&File, Option<i64>)>> = BTreeMap::new();
        for f in group {
            let part = (f.kind == "movie")
                .then(|| names::part(&stem(&f.path)))
                .flatten();
            let key = match &part {
                Some((rest, _)) => {
                    let dir = Path::new(&f.path).parent().unwrap_or(Path::new(""));
                    format!("p{}/{}", dir.display(), rest.to_lowercase())
                }
                None => format!("f{}", f.id),
            };
            sets.entry(key).or_default().push((f, part.map(|p| p.1)));
        }
        let mut versions: Vec<Vec<(&File, Option<i64>)>> = sets
            .into_values()
            .map(|mut set| {
                let mut numbers: Vec<_> = set.iter().filter_map(|x| x.1).collect();
                numbers.sort();
                numbers.dedup();
                if numbers.len() < 2 {
                    // A lone "part 2" is just a file.
                    set.iter_mut().for_each(|x| x.1 = None);
                }
                set.sort_by_key(|(f, p)| (*p, f.id));
                set
            })
            .flat_map(|set| {
                // Without parts, each file is a version of its own.
                if set[0].1.is_none() {
                    set.into_iter().map(|x| vec![x]).collect()
                } else {
                    vec![set]
                }
            })
            .collect();
        versions.sort_by_key(|v| {
            let head = v[0].0;
            (
                head.broken,
                std::cmp::Reverse(head.height.unwrap_or(0)),
                std::cmp::Reverse(v.iter().map(|x| x.0.size).sum::<i64>()),
                head.id,
            )
        });
        let primary = versions[0][0].0.id;
        for (i, v) in versions.iter().enumerate() {
            let head = v[0].0.id;
            for (f, part) in v {
                let version_of = (i > 0).then_some(primary);
                let part_of = (f.id != head).then_some(head);
                out.insert(f.id, (version_of, part_of, *part));
            }
        }
    }
    out
}

/// Recomputes versions and parts, and moves watch state from files that stop being listed to
/// the version that is.
pub async fn regroup(pool: &SqlitePool) -> Result<()> {
    let files: Vec<File> = sqlx::query_as(
        "SELECT id, kind, library_id, show_id, season, episode, tmdb_id, title, year, path, size,
           CAST(json_extract(media, '$.video.height') AS INTEGER) AS height,
           probe_error IS NOT NULL AS broken
         FROM items",
    )
    .fetch_all(pool)
    .await?;
    let now: HashMap<i64, Place> =
        sqlx::query_as::<_, (i64, Option<i64>, Option<i64>, Option<i64>)>(
            "SELECT id, version_of, part_of, part FROM items",
        )
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|(id, v, p, n)| (id, (v, p, n)))
        .collect();
    let plan = plan(&files);
    let changed: Vec<_> = plan
        .iter()
        .filter(|(id, place)| now.get(id) != Some(place))
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    for (id, (version_of, part_of, part)) in &changed {
        sqlx::query("UPDATE items SET version_of = ?, part_of = ?, part = ? WHERE id = ?")
            .bind(version_of)
            .bind(part_of)
            .bind(part)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        // A version that isn't listed any more: its watch state now lives on the listed one.
        if let (Some(to), None) = (version_of, part) {
            sqlx::query(
                "INSERT INTO user_item_state (user_id, item_id, position_seconds, played, play_count, last_played_at)
                 SELECT user_id, ?2, position_seconds, played, play_count, last_played_at
                 FROM user_item_state WHERE item_id = ?1 AND true
                 ON CONFLICT(user_id, item_id) DO UPDATE SET
                   position_seconds = CASE WHEN COALESCE(excluded.last_played_at, 0) > COALESCE(user_item_state.last_played_at, 0)
                     THEN excluded.position_seconds ELSE user_item_state.position_seconds END,
                   played = MAX(user_item_state.played, excluded.played),
                   play_count = MAX(user_item_state.play_count, excluded.play_count),
                   last_played_at = MAX(COALESCE(user_item_state.last_played_at, 0), COALESCE(excluded.last_played_at, 0))",
            )
            .bind(id)
            .bind(to)
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM user_item_state WHERE item_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    tracing::info!(changed = changed.len(), "regrouped versions");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie(id: i64, path: &str, height: i64, size: i64) -> File {
        File {
            id,
            kind: "movie".into(),
            library_id: Some(1),
            show_id: None,
            season: None,
            episode: None,
            tmdb_id: None,
            title: "Made Up Film".into(),
            year: Some(2001),
            path: path.into(),
            size,
            height: Some(height),
            broken: false,
        }
    }

    fn episode(id: i64, path: &str, ep: i64) -> File {
        File {
            kind: "episode".into(),
            show_id: Some(7),
            season: Some(1),
            episode: Some(ep),
            title: format!("Episode {ep}"),
            year: None,
            ..movie(id, path, 720, 100)
        }
    }

    #[test]
    fn best_version_is_listed() {
        let p = plan(&[
            movie(1, "/m/Made Up Film (2001)/film.720p.mkv", 720, 10),
            movie(2, "/m/Made Up Film (2001)/film.1080p.mkv", 1080, 5),
            movie(3, "/m/Made Up Film copy.mkv", 1080, 5),
        ]);
        assert_eq!(p[&2], (None, None, None));
        assert_eq!(p[&1], (Some(2), None, None));
        assert_eq!(p[&3], (Some(2), None, None));
    }

    #[test]
    fn a_file_that_cant_play_is_not_the_listed_one() {
        let mut broken = movie(1, "/m/a.mkv", 2160, 50);
        broken.broken = true;
        let p = plan(&[broken, movie(2, "/m/b.mkv", 480, 1)]);
        assert_eq!(p[&2], (None, None, None));
        assert_eq!(p[&1], (Some(2), None, None));
    }

    #[test]
    fn different_titles_and_libraries_stay_apart() {
        let mut other = movie(2, "/m/Other.mkv", 720, 1);
        other.title = "Another Film".into();
        let mut elsewhere = movie(3, "/k/Made Up Film.mkv", 720, 1);
        elsewhere.library_id = Some(2);
        let p = plan(&[movie(1, "/m/Made Up Film.mkv", 720, 1), other, elsewhere]);
        assert!(p.values().all(|x| *x == (None, None, None)));
    }

    #[test]
    fn same_match_is_the_same_title() {
        let mut a = movie(1, "/m/Made.Up.Film.2001.mkv", 1080, 1);
        let mut b = movie(2, "/m/Gjort Upp.mkv", 720, 1);
        a.tmdb_id = Some(55);
        b.tmdb_id = Some(55);
        b.title = "Gjort upp".into();
        let p = plan(&[a, b]);
        assert_eq!(p[&2], (Some(1), None, None));
    }

    #[test]
    fn parts_play_as_one() {
        let p = plan(&[
            movie(5, "/m/Coll/Made.Up.Film.2001.cd2.mp4", 576, 10),
            movie(4, "/m/Coll/Made.Up.Film.2001.cd1.mp4", 576, 10),
        ]);
        assert_eq!(p[&4], (None, None, Some(1)));
        assert_eq!(p[&5], (None, Some(4), Some(2)));
    }

    #[test]
    fn a_lone_part_is_just_a_file() {
        let p = plan(&[movie(1, "/m/Made Up Film - Part 2.mkv", 720, 1)]);
        assert_eq!(p[&1], (None, None, None));
    }

    #[test]
    fn episodes_group_by_number_but_not_segments() {
        let p = plan(&[
            episode(1, "/tv/Show/Show.S01E01.720p.mkv", 1),
            episode(2, "/tv/Show/Show.S01E01.Extended.720p.mkv", 1),
            episode(3, "/tv/Show/Show.S01E02a.First.Story.mkv", 2),
            episode(4, "/tv/Show/Show.S01E02b.Second.Story.mkv", 2),
            episode(5, "/tv/Show/Show.S01E03.Title.mkv", 3),
        ]);
        assert_eq!(p[&2], (Some(1), None, None));
        for id in [1, 3, 4, 5] {
            assert_eq!(p[&id], (None, None, None), "item {id}");
        }
    }
}
