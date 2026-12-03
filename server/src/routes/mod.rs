pub(crate) mod archive;
pub(crate) mod casting;
pub(crate) mod compat;
pub(crate) mod downloader;
pub(crate) mod engine;
pub(crate) mod hls;

pub(crate) mod peers;
pub(crate) mod proxy;
pub(crate) mod stream;
pub(crate) mod subtitles;
pub(crate) mod system;
pub(crate) mod update;
pub(crate) mod youtube;

/// Parses a single HTTP `Range` header value into an inclusive `(start, end)` byte range
/// validated against `size`.
pub(crate) fn parse_range(header: &str, size: u64) -> Option<(u64, u64)> {
    if size == 0 {
        return None;
    }
    let parsed = http_range_header::parse_range_header(header).ok()?;
    let ranges = parsed.validate(size).ok()?;
    let [range] = ranges.as_slice() else {
        return None;
    };
    Some((*range.start(), *range.end()))
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn parse_range_clamps_end_and_rejects_multipart() {
        assert_eq!(parse_range("bytes=0-99", 10), Some((0, 9)));
        assert_eq!(parse_range("bytes=0-1, 4-5", 10), None);
    }
}
