use bendy::decoding::{Decoder, DictDecoder, FromBencode};
use sha1::{Digest, Sha1};

pub(crate) struct Torrent {
    pub info_hash: String,
    pub files: Vec<TorrentFile>,
    pub _name: Option<String>,
}

pub(crate) struct TorrentFile {
    pub path: String,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Parsed from torrent metadata and verified in unit tests"
        )
    )]
    pub length: u64,
}

pub(crate) fn parse_torrent(bytes: &[u8]) -> Result<Torrent, String> {
    let mut decoder = Decoder::new(bytes);
    let root = decoder
        .next_object()
        .map_err(|e| format!("Invalid bencode: {e}"))?
        .ok_or_else(|| "Invalid bencode".to_string())?;
    let mut root_dict = root.try_into_dictionary().map_err(|_| "Root not a dict")?;

    while let Some((key, value)) = root_dict
        .next_pair()
        .map_err(|e| format!("Invalid bencode: {e}"))?
    {
        if key == b"info" {
            let info_dict = value.try_into_dictionary().map_err(|_| "Info not a dict")?;
            return parse_info_dict(info_dict);
        }
    }

    Err("Missing info dict".to_string())
}

fn parse_info_dict(mut info_dict: DictDecoder<'_, '_>) -> Result<Torrent, String> {
    let mut name: Option<String> = None;
    let mut single_length: u64 = 0;
    let mut multi_files: Option<Vec<TorrentFile>> = None;

    while let Some((key, value)) = info_dict
        .next_pair()
        .map_err(|e| format!("Invalid info dict: {e}"))?
    {
        match key {
            b"name" => {
                name = String::decode_bencode_object(value).ok();
            }
            b"length" => {
                single_length =
                    u64::try_from(i64::decode_bencode_object(value).unwrap_or(0)).unwrap_or(0);
            }
            b"files" => {
                if let Ok(mut files_list) = value.try_into_list() {
                    let mut parsed = Vec::new();
                    while let Some(entry) = files_list
                        .next_object()
                        .map_err(|e| format!("Invalid files entry: {e}"))?
                    {
                        if let Ok(file) = parse_file_dict(entry.try_into_dictionary())
                            && let Some(file) = file
                        {
                            parsed.push(file);
                        }
                    }
                    multi_files = Some(parsed);
                }
            }
            _ => {}
        }
    }

    let info_bytes = info_dict
        .into_raw()
        .map_err(|e| format!("Could not extract info bytes: {e}"))?;
    let info_hash = sha1_str(info_bytes);

    let files = match multi_files {
        Some(files) => files,
        None => name
            .iter()
            .map(|path| TorrentFile {
                path: path.clone(),
                length: single_length,
            })
            .collect(),
    };

    Ok(Torrent {
        info_hash,
        files,
        _name: name,
    })
}

fn parse_file_dict(
    dict_res: Result<DictDecoder<'_, '_>, bendy::decoding::Error>,
) -> Result<Option<TorrentFile>, String> {
    let Ok(mut f_dict) = dict_res else {
        return Ok(None);
    };

    let mut length: u64 = 0;
    let mut path_parts: Vec<String> = Vec::new();

    while let Some((key, value)) = f_dict
        .next_pair()
        .map_err(|e| format!("Invalid file dict: {e}"))?
    {
        match key {
            b"length" => {
                length = u64::try_from(i64::decode_bencode_object(value).unwrap_or(0)).unwrap_or(0);
            }
            b"path" => {
                if let Ok(mut p_list) = value.try_into_list() {
                    while let Some(part) = p_list
                        .next_object()
                        .map_err(|e| format!("Invalid path entry: {e}"))?
                    {
                        if let Ok(s) = String::decode_bencode_object(part) {
                            path_parts.push(s);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if path_parts.is_empty() {
        Ok(None)
    } else {
        Ok(Some(TorrentFile {
            path: path_parts.join("/"),
            length,
        }))
    }
}

pub(crate) fn sha1_digest(data: &[u8]) -> [u8; 20] {
    Sha1::digest(data).into()
}

fn sha1_str(data: &[u8]) -> String {
    let digest = sha1_digest(data);
    hex::encode(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_digest_matches_standard_vectors() {
        assert_eq!(
            hex::encode(sha1_digest(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            hex::encode(sha1_digest(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }

    #[test]
    fn parse_torrent_computes_info_hash_and_single_file() {
        let info = b"d6:lengthi1234e4:name9:movie.mkv12:piece lengthi16384e6:pieces20:01234567890123456789e";
        let mut torrent_bytes = b"d4:info".to_vec();
        torrent_bytes.extend_from_slice(info);
        torrent_bytes.push(b'e');

        let torrent = parse_torrent(&torrent_bytes).expect("valid bencoded torrent");
        assert_eq!(torrent.info_hash, hex::encode(sha1_digest(info)));
        assert_eq!(torrent.files.len(), 1);
        assert_eq!(torrent.files[0].path, "movie.mkv");
        assert_eq!(torrent.files[0].length, 1234);
    }

    #[test]
    fn parse_torrent_handles_multi_file() {
        let info = b"d5:filesld6:lengthi100e4:pathl3:sub9:video.mp4eed6:lengthi50e4:pathl8:subs.srteee4:name6:season12:piece lengthi16384e6:pieces20:01234567890123456789e";
        let mut torrent_bytes = b"d4:info".to_vec();
        torrent_bytes.extend_from_slice(info);
        torrent_bytes.push(b'e');

        let torrent = parse_torrent(&torrent_bytes).expect("valid multi-file torrent");
        assert_eq!(torrent.info_hash, hex::encode(sha1_digest(info)));
        assert_eq!(torrent.files.len(), 2);
        assert_eq!(torrent.files[0].path, "sub/video.mp4");
        assert_eq!(torrent.files[0].length, 100);
        assert_eq!(torrent.files[1].path, "subs.srt");
        assert_eq!(torrent.files[1].length, 50);
    }
}
