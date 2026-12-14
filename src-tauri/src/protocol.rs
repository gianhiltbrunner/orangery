//! `pwfile://` serves files for previews (images, PDFs, Markdown images), but
//! only from the folder that is open right now. Unlike Tauri's asset protocol,
//! whose scope can only grow, switching folders revokes access to the old one.
//! The open folder's repository's other work trees count as part of it.

use std::borrow::Cow;
use std::path::Path;

use percent_encoding::percent_decode_str;
use tauri::http::{header, Response, StatusCode};

use crate::fs::resolve_within;
use crate::git::within_repo;

pub const SCHEME: &str = "pwfile";

/// Answers a request for `uri_path` (the URL path, e.g. `/%2FUsers%2F…`).
pub fn serve(root: Option<&Path>, uri_path: &str) -> Response<Cow<'static, [u8]>> {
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
    match std::fs::read(&file) {
        Ok(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type(&file))
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            // pdf.js fetches from the app's own origin.
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Cow::Owned(bytes))
            .unwrap(),
        Err(_) => status(StatusCode::NOT_FOUND),
    }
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
    use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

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

        let ok = serve(Some(&open), &url_path(&open.join("a b.png")));
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(ok.body().as_ref(), b"png");

        assert_eq!(serve(Some(&open), &url_path(&root.join("secret.txt"))).status(), StatusCode::FORBIDDEN);
        assert_eq!(
            serve(Some(&open), &url_path(&open.join("../secret.txt"))).status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(serve(Some(&open), &url_path(&open.join("missing.png"))).status(), StatusCode::NOT_FOUND);
        assert_eq!(serve(Some(&open), &url_path(&open)).status(), StatusCode::NOT_FOUND);
        assert_eq!(serve(None, &url_path(&open.join("a b.png"))).status(), StatusCode::FORBIDDEN);
    }



    #[test]
    fn serves_images_from_the_repositorys_other_worktrees() {
        let (_tmp, root, wt, other) = crate::git::testing::repo_and_worktree();
        std::fs::write(wt.join("shot.png"), b"png").unwrap();
        std::fs::write(other.join("shot.png"), b"png").unwrap();
        let ok = serve(Some(&root), &url_path(&wt.join("shot.png")));
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.body().as_ref(), b"png");
        assert_eq!(serve(Some(&root), &url_path(&other.join("shot.png"))).status(), StatusCode::FORBIDDEN);
        assert_eq!(serve(Some(&root), &url_path(&wt.join("missing.png"))).status(), StatusCode::NOT_FOUND);
        assert_eq!(serve(Some(&root), &url_path(&wt)).status(), StatusCode::NOT_FOUND);
        // Not without a folder open.
        assert_eq!(serve(None, &url_path(&wt.join("shot.png"))).status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn sets_safety_headers() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(root.join("doc.PDF"), b"%PDF").unwrap();
        let r = serve(Some(&root), &url_path(&root.join("doc.PDF")));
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
        assert_eq!(serve(Some(&root), "/%FF%FE").status(), StatusCode::BAD_REQUEST);
        // A relative path never canonicalizes into the root.
        assert_ne!(serve(Some(&root), "/relative.png").status(), StatusCode::OK);
        // Malformed escapes pass through literally and simply don't match a file.
        assert_eq!(serve(Some(&root), &format!("{}%2", url_path(&root.join("x")))).status(), StatusCode::NOT_FOUND);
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
        let status = serve(Some(&root), &url_path(&file)).status();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        if !readable {
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
    }
}
