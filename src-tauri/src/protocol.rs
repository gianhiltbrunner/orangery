//! `pwfile://` serves files for previews (images, PDFs, Markdown images), but
//! only from the folder that is open right now. Unlike Tauri's asset protocol,
//! whose scope can only grow, switching folders revokes access to the old one.
//! The open folder's repository's other work trees count as part of it.

use std::borrow::Cow;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use percent_encoding::percent_decode_str;
use tauri::http::{Response, StatusCode, header};

use crate::fs::resolve_within;
use crate::git::within_repo;

pub const SCHEME: &str = "pwfile";

/// Answers a request for `uri_path` (the URL path, e.g. `/%2FUsers%2F…`).
/// `range` is the request's `Range` header: a single byte range is answered
/// with just that slice (pdf.js loads large PDFs piece by piece).
pub fn serve(root: Option<&Path>, uri_path: &str, range: Option<&str>) -> Response<Cow<'static, [u8]>> {
    let Some(root) = root else { return status(StatusCode::FORBIDDEN) };
    let Ok(decoded) = percent_decode_str(uri_path.trim_start_matches('/')).decode_utf8() else {
        return status(StatusCode::BAD_REQUEST);
    };
    let file = match within_repo(root, Path::new(decoded.as_ref()), resolve_within) {
        Ok((_, f)) if f.is_file() => f,
        Ok(_) => return status(StatusCode::NOT_FOUND),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return status(StatusCode::FORBIDDEN),
        Err(_) => return status(StatusCode::NOT_FOUND),
    };
    let Ok(mut f) = std::fs::File::open(&file) else { return status(StatusCode::NOT_FOUND) };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return status(StatusCode::NOT_FOUND) };
    let builder = Response::builder()
        .header(header::CONTENT_TYPE, content_type(&file))
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        // pdf.js fetches from the app's own origin.
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "Accept-Ranges, Content-Range, Content-Length")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store");
    match range.map(|r| parse_range(r, len)) {
        // No range, or one we don't do (several at once): the whole file.
        None | Some(Range::Ignore) => {
            let mut bytes = Vec::with_capacity(len as usize);
            match f.read_to_end(&mut bytes) {
                Ok(_) => builder.status(StatusCode::OK).body(Cow::Owned(bytes)).unwrap(),
                Err(_) => status(StatusCode::NOT_FOUND),
            }
        }
        Some(Range::Unsatisfiable) => builder
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{len}"))
            .body(Cow::Borrowed(&[][..]))
            .unwrap(),
        Some(Range::Bytes(start, end)) => {
            let mut bytes = vec![0; (end - start + 1) as usize];
            match f.seek(SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut bytes)) {
                Ok(()) => builder
                    .status(StatusCode::PARTIAL_CONTENT)
                    .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
                    .body(Cow::Owned(bytes))
                    .unwrap(),
                Err(_) => status(StatusCode::NOT_FOUND),
            }
        }
    }
}

/// A `500` for a request whose handler failed unexpectedly.
pub fn internal_error() -> Response<Cow<'static, [u8]>> {
    status(StatusCode::INTERNAL_SERVER_ERROR)
}

#[derive(Debug, PartialEq, Eq)]
enum Range {
    /// First and last byte, inclusive, within the file.
    Bytes(u64, u64),
    Unsatisfiable,
    /// Malformed, another unit or several ranges: served whole, as HTTP allows.
    Ignore,
}

/// A `Range` header (`bytes=0-99`, `bytes=100-`, `bytes=-500`) for a file of
/// `len` bytes.
fn parse_range(header: &str, len: u64) -> Range {
    let Some(spec) = header.trim().strip_prefix("bytes=") else { return Range::Ignore };
    if spec.contains(',') {
        return Range::Ignore;
    }
    let Some((a, b)) = spec.trim().split_once('-') else { return Range::Ignore };
    let num =
        |s: &str| if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) { None } else { s.parse::<u64>().ok() };
    let (start, end) = match (a.trim(), b.trim()) {
        ("", "") => return Range::Ignore,
        ("", suffix) => match num(suffix) {
            Some(0) => return Range::Unsatisfiable,
            Some(n) => (len.saturating_sub(n), len.saturating_sub(1)),
            None => return Range::Ignore,
        },
        (start, "") => match num(start) {
            Some(s) => (s, len.saturating_sub(1)),
            None => return Range::Ignore,
        },
        (start, end) => match (num(start), num(end)) {
            (Some(s), Some(e)) if s <= e => (s, e.min(len.saturating_sub(1))),
            _ => return Range::Ignore,
        },
    };
    if len == 0 || start >= len {
        return Range::Unsatisfiable;
    }
    Range::Bytes(start, end)
}

fn status(code: StatusCode) -> Response<Cow<'static, [u8]>> {
    Response::builder().status(code).body(Cow::Borrowed(&[][..])).unwrap()
}

fn content_type(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

    fn url_path(p: &Path) -> String {
        format!("/{}", utf8_percent_encode(&p.to_string_lossy(), NON_ALPHANUMERIC))
    }

    #[test]
    fn serves_files_inside_root_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(root.join("open")).unwrap();
        std::fs::write(root.join("open/a b.png"), b"png").unwrap();
        std::fs::write(root.join("secret.txt"), b"no").unwrap();
        let open = root.join("open");

        let ok = serve(Some(&open), &url_path(&open.join("a b.png")), None);
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(ok.body().as_ref(), b"png");

        assert_eq!(serve(Some(&open), &url_path(&root.join("secret.txt")), None).status(), StatusCode::FORBIDDEN);
        assert_eq!(serve(Some(&open), &url_path(&open.join("../secret.txt")), None).status(), StatusCode::FORBIDDEN);
        assert_eq!(serve(Some(&open), &url_path(&open.join("missing.png")), None).status(), StatusCode::NOT_FOUND);
        assert_eq!(serve(Some(&open), &url_path(&open), None).status(), StatusCode::NOT_FOUND);
        assert_eq!(serve(None, &url_path(&open.join("a b.png")), None).status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn serves_images_from_the_repositorys_other_worktrees() {
        let (_tmp, root, wt, other) = crate::git::testing::repo_and_worktree();
        std::fs::write(wt.join("shot.png"), b"png").unwrap();
        std::fs::write(other.join("shot.png"), b"png").unwrap();
        let ok = serve(Some(&root), &url_path(&wt.join("shot.png")), None);
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.body().as_ref(), b"png");
        assert_eq!(serve(Some(&root), &url_path(&other.join("shot.png")), None).status(), StatusCode::FORBIDDEN);
        assert_eq!(serve(Some(&root), &url_path(&wt.join("missing.png")), None).status(), StatusCode::NOT_FOUND);
        assert_eq!(serve(Some(&root), &url_path(&wt), None).status(), StatusCode::NOT_FOUND);
        // Not without a folder open.
        assert_eq!(serve(None, &url_path(&wt.join("shot.png")), None).status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn sets_safety_headers() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(root.join("doc.PDF"), b"%PDF").unwrap();
        let r = serve(Some(&root), &url_path(&root.join("doc.PDF")), None);
        assert_eq!(r.headers()[header::CONTENT_TYPE], "application/pdf", "extensions are case-insensitive");
        assert_eq!(r.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(r.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    }

    #[test]
    fn bad_percent_encoding_is_a_bad_request() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        // %FF decodes to a byte that isn't UTF-8.
        assert_eq!(serve(Some(&root), "/%FF%FE", None).status(), StatusCode::BAD_REQUEST);
        // A relative path never canonicalizes into the root.
        assert_ne!(serve(Some(&root), "/relative.png", None).status(), StatusCode::OK);
        // Malformed escapes pass through literally and simply don't match a file.
        assert_eq!(
            serve(Some(&root), &format!("{}%2", url_path(&root.join("x"))), None).status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn serves_byte_ranges() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        let file = root.join("doc.pdf");
        std::fs::write(&file, b"0123456789").unwrap();
        let get = |range: &str| serve(Some(&root), &url_path(&file), Some(range));

        let whole = serve(Some(&root), &url_path(&file), None);
        assert_eq!(whole.status(), StatusCode::OK);
        assert_eq!(whole.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(whole.body().as_ref(), b"0123456789");

        for (range, body, content_range) in [
            ("bytes=0-3", &b"0123"[..], "bytes 0-3/10"),
            ("bytes=7-", b"789", "bytes 7-9/10"),
            ("bytes=-2", b"89", "bytes 8-9/10"),
            ("bytes=8-100", b"89", "bytes 8-9/10"),
            ("bytes=-100", b"0123456789", "bytes 0-9/10"),
            ("bytes=5-5", b"5", "bytes 5-5/10"),
        ] {
            let r = get(range);
            assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT, "{range}");
            assert_eq!(r.body().as_ref(), body, "{range}");
            assert_eq!(r.headers()[header::CONTENT_RANGE], content_range, "{range}");
            assert_eq!(r.headers()[header::CONTENT_TYPE], "application/pdf");
            assert_eq!(r.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        }
        for range in ["bytes=10-", "bytes=20-30", "bytes=-0"] {
            let r = get(range);
            assert_eq!(r.status(), StatusCode::RANGE_NOT_SATISFIABLE, "{range}");
            assert_eq!(r.headers()[header::CONTENT_RANGE], "bytes */10");
            assert!(r.body().is_empty());
        }
        // Several ranges, other units and nonsense: the whole file.
        for range in ["bytes=0-1,4-5", "items=0-1", "bytes=3-1", "bytes=a-b", "bytes=-", "0-1", "bytes=+1-2"] {
            let r = get(range);
            assert_eq!(r.status(), StatusCode::OK, "{range}");
            assert_eq!(r.body().as_ref(), b"0123456789");
        }
    }

    #[test]
    fn ranges_dont_widen_access() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(root.join("open")).unwrap();
        std::fs::write(root.join("secret.pdf"), b"secret").unwrap();
        let open = root.join("open");
        let r = serve(Some(&open), &url_path(&root.join("secret.pdf")), Some("bytes=0-2"));
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        assert!(r.body().is_empty());
        let r = serve(None, &url_path(&root.join("secret.pdf")), Some("bytes=0-2"));
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        assert_eq!(parse_range("bytes=0-0", 0), Range::Unsatisfiable, "nothing to serve in an empty file");
    }

    #[test]
    fn maps_extensions_to_content_types() {
        for (name, ty) in [
            ("a.png", "image/png"),
            ("a.jpg", "image/jpeg"),
            ("a.JPEG", "image/jpeg"),
            ("a.gif", "image/gif"),
            ("a.webp", "image/webp"),
            ("a.avif", "image/avif"),
            ("a.bmp", "image/bmp"),
            ("a.ico", "image/x-icon"),
            ("a.svg", "image/svg+xml"),
            ("a.pdf", "application/pdf"),
            ("a.html", "application/octet-stream"),
            ("Makefile", "application/octet-stream"),
        ] {
            assert_eq!(content_type(Path::new(name)), ty, "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_file_is_not_found() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        let file = root.join("a.png");
        std::fs::write(&file, b"png").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::read(&file).is_ok(); // root ignores permissions
        let status = serve(Some(&root), &url_path(&file), None).status();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        if !readable {
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
    }
}
