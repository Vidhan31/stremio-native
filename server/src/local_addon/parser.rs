use parse_torrent_title::{ParsedTitle, Value};
use std::path::Path;

const SUPPORTED_EXTENSIONS: &[&str] = &[
    "mkv", "avi", "mp4", "wmv", "vp8", "mov", "mpg", "mp3", "flac",
];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VideoMetadata {
    pub name: Option<String>,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<Vec<i32>>,
    pub disk_number: Option<i32>,
    pub type_: String,
    pub imdb_id: Option<String>,
    pub tags: Vec<String>,
}

fn is_supported_media_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            SUPPORTED_EXTENSIONS
                .iter()
                .any(|supported| ext.eq_ignore_ascii_case(supported))
        })
}

fn extract_year(parsed: &ParsedTitle) -> Option<i32> {
    match parsed.year()? {
        Value::Int(year) => i32::try_from(*year).ok(),
        Value::Str(range) => range.split('-').next()?.parse::<i32>().ok(),
        _ => None,
    }
}

fn extract_season(parsed: &ParsedTitle) -> Option<i32> {
    parsed
        .season()
        .or_else(|| {
            parsed
                .seasons()
                .and_then(|seasons| seasons.first().copied())
        })
        .and_then(|season| i32::try_from(season).ok())
}

fn extract_episodes(parsed: &ParsedTitle) -> Option<Vec<i32>> {
    let episodes: Vec<i32> = parsed
        .episodes()
        .map(|eps| {
            eps.iter()
                .filter_map(|&ep| i32::try_from(ep).ok())
                .collect()
        })
        .unwrap_or_default();
    (!episodes.is_empty()).then_some(episodes)
}

fn extract_disk_number(parsed: &ParsedTitle) -> Option<i32> {
    parsed
        .volumes()
        .and_then(|volumes| volumes.first().copied())
        .and_then(|volume| i32::try_from(volume).ok())
}

fn determine_type(
    parsed: &ParsedTitle,
    year: Option<i32>,
    season: Option<i32>,
    episode: Option<&[i32]>,
    disk_number: Option<i32>,
) -> &'static str {
    if (season.is_some() && episode.is_some()) || parsed.date().is_some() {
        "series"
    } else if year.is_some()
        || disk_number.is_some()
        || parsed.resolution().is_some()
        || parsed.source().is_some()
        || parsed.codec().is_some()
    {
        "movie"
    } else {
        "other"
    }
}

fn extract_tags(parsed: &ParsedTitle, filename: &str) -> Vec<String> {
    let mut tags = Vec::new();
    if let Some(resolution) = parsed.resolution() {
        tags.push(resolution.to_string());
        if matches!(resolution, "1080p" | "2160p" | "4k") {
            tags.push("hd".to_string());
        }
    }
    let lower = filename.to_ascii_lowercase();
    if lower.contains("sample") || lower.contains("etrg") {
        tags.push("sample".to_string());
    }
    tags
}

pub(crate) fn parse_filename(path: &Path) -> Option<VideoMetadata> {
    if !is_supported_media_file(path) {
        return None;
    }

    let filename = path.file_name()?.to_str()?;
    let parsed = parse_torrent_title::parse(filename);

    let year = extract_year(&parsed);
    let season = extract_season(&parsed);
    let episode = extract_episodes(&parsed);
    let disk_number = extract_disk_number(&parsed);
    let type_ = determine_type(&parsed, year, season, episode.as_deref(), disk_number).to_string();

    let title = parsed.title().trim();
    let name = if !title.is_empty() {
        Some(title.to_string())
    } else {
        path.file_stem()?
            .to_str()
            .map(|stem| stem.replace(['.', '_'], " "))
    };

    let tags = extract_tags(&parsed, filename);

    Some(VideoMetadata {
        name,
        year,
        season,
        episode,
        disk_number,
        type_,
        imdb_id: None,
        tags,
    })
}

#[cfg(test)]
mod tests {
    use super::parse_filename;
    use std::path::Path;

    #[test]
    fn parses_compact_season_episode() {
        let meta = parse_filename(Path::new("Some.Show.S01E02.mkv")).unwrap();

        assert_eq!(meta.name.as_deref(), Some("Some Show"));
        assert_eq!(meta.season, Some(1));
        assert_eq!(meta.episode, Some(vec![2]));
        assert_eq!(meta.type_, "series");
    }

    #[test]
    fn parses_leading_episode_marker() {
        let meta = parse_filename(Path::new("E02.Some.Show.mkv")).unwrap();

        assert_eq!(meta.name.as_deref(), Some("E02 Some Show"));
        assert_eq!(meta.episode, Some(vec![2]));
    }

    #[test]
    fn parses_scene_movie_release() {
        let meta =
            parse_filename(Path::new("Inception.2010.1080p.BluRay.x264-SPARKS.mkv")).unwrap();

        assert_eq!(meta.name.as_deref(), Some("Inception"));
        assert_eq!(meta.year, Some(2010));
        assert_eq!(meta.season, None);
        assert_eq!(meta.episode, None);
        assert_eq!(meta.type_, "movie");
        assert!(meta.tags.contains(&"1080p".to_string()));
        assert!(meta.tags.contains(&"hd".to_string()));
    }

    #[test]
    fn parses_multi_episode_series_release() {
        let meta = parse_filename(Path::new(
            "The.Last.of.Us.S01E01E02.2160p.WEB-DL.DDP5.1.HDR.HEVC-NTb.mkv",
        ))
        .unwrap();

        assert_eq!(meta.name.as_deref(), Some("The Last of Us"));
        assert_eq!(meta.season, Some(1));
        assert_eq!(meta.episode, Some(vec![1, 2]));
        assert_eq!(meta.type_, "series");
        assert!(meta.tags.contains(&"4k".to_string()) || meta.tags.contains(&"2160p".to_string()));
        assert!(meta.tags.contains(&"hd".to_string()));
    }

    #[test]
    fn rejects_non_media_extensions() {
        assert_eq!(parse_filename(Path::new("Inception.2010.1080p.srt")), None);
        assert_eq!(parse_filename(Path::new("README.txt")), None);
    }
}
