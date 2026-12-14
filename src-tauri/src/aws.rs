//! AWS for sandboxed agents, without the secret ever entering the sandbox.
//!
//! The sandbox's AWS config points `endpoint_url` at this proxy (through
//! sbx's, as `host.docker.internal`), with a per-tab placeholder access key
//! and a fake secret. The SDK signs with those; the signature is useless.
//! Here the request's credential scope says which service and region it is
//! for, the placeholder key says which tab (and so which host profile), and
//! the request is signed again with that profile's real credentials (from
//! `aws configure export-credentials`, so SSO, roles and MFA work) and sent to
//! the real AWS endpoint over HTTPS. The upstream host is derived from the
//! scope, never from the request's Host header, so this can only reach AWS.
//!
//! Calls that answer with credentials of their own (`sts:GetSessionToken`,
//! `sts:AssumeRole`, `iam:CreateAccessKey`, …) are refused: they would put a
//! working AWS secret in the sandbox, usable without Orangery and after the
//! tab is gone. See [`refused_action`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};

/// Largest request body passed through (S3 uploads above this should use
/// multipart uploads, which send smaller parts).
const MAX_BODY: usize = 64 * 1024 * 1024;
/// How long exported credentials are reused before asking the CLI again.
const CREDENTIALS_TTL: Duration = Duration::from_secs(5 * 60);
/// The fake secret the sandbox signs with. Its signature is replaced here.
pub const PLACEHOLDER_SECRET: &str = "orangery-placeholder-the-real-key-stays-on-the-host";

/// Which host profile and region a tab's placeholder key stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub profile: String,
    pub region: String,
    pub sandbox: String,
}

#[derive(Debug, Clone)]
struct Credentials {
    access_key: String,
    secret_key: String,
    token: Option<String>,
}

/// The proxy's state: tabs by placeholder key, and cached credentials.
pub struct Proxy {
    sessions: Mutex<HashMap<String, Session>>,
    credentials: Mutex<HashMap<String, (Credentials, Instant)>>,
    client: reqwest::Client,
    /// Where credentials come from; replaced in tests.
    exporter: Box<dyn Fn(&str) -> Result<Credentials, String> + Send + Sync>,
    /// Where requests go: https://<host>; replaced in tests.
    upstream: Box<dyn Fn(&str) -> String + Send + Sync>,
}

impl Default for Proxy {
    fn default() -> Self {
        Self {
            sessions: Mutex::default(),
            credentials: Mutex::default(),
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("HTTP client"),
            exporter: Box::new(export_credentials),
            upstream: Box::new(|host| format!("https://{host}")),
        }
    }
}

impl Proxy {
    /// Lets the tab whose placeholder key is `akid` use AWS as `session` says.
    pub fn register(&self, akid: &str, session: Session) {
        self.sessions.lock().unwrap().insert(akid.to_owned(), session);
    }

    pub fn unregister_sandbox(&self, sandbox: &str) {
        self.sessions.lock().unwrap().retain(|_, s| s.sandbox != sandbox);
    }

    fn credentials(&self, profile: &str) -> Result<Credentials, String> {
        if let Some((c, at)) = self.credentials.lock().unwrap().get(profile) {
            if at.elapsed() < CREDENTIALS_TTL {
                return Ok(c.clone());
            }
        }
        let c = (self.exporter)(profile)?;
        self.credentials.lock().unwrap().insert(profile.to_owned(), (c.clone(), Instant::now()));
        Ok(c)
    }
}

/// Starts the proxy on a random 127.0.0.1 port (on Tauri's runtime).
pub fn serve(proxy: Arc<Proxy>) -> anyhow::Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let app = axum::Router::new().fallback(move |req: Request| {
        let proxy = proxy.clone();
        async move { handle(proxy, req).await }
    });
    tauri::async_runtime::spawn(async move {
        match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => {
                if let Err(e) = axum::serve(listener, app).await {
                    eprintln!("orangery: AWS proxy stopped: {e}");
                }
            }
            Err(e) => eprintln!("orangery: AWS proxy failed to start: {e}"),
        }
    });
    Ok(port)
}

/// An AWS-style error the CLI and SDKs show to the agent.
fn error(status: StatusCode, message: &str) -> Response {
    let message = message.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let body = format!(
        "<ErrorResponse><Error><Type>Sender</Type><Code>OrangeryAwsProxy</Code><Message>{message}</Message></Error></ErrorResponse>"
    );
    (status, [("content-type", "text/xml")], body).into_response()
}

async fn handle(proxy: Arc<Proxy>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let Some(scope) = parts.headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(parse_authorization) else {
        return error(StatusCode::FORBIDDEN, "Orangery's AWS proxy needs SigV4-signed requests (presigned URLs aren't supported)");
    };
    let Some(session) = proxy.sessions.lock().unwrap().get(&scope.akid).cloned() else {
        return error(StatusCode::FORBIDDEN, "unknown access key: this sandbox isn't set up for AWS in Orangery");
    };
    let path = parts.uri.path();
    let Some(host) = upstream_host(&scope.service, &scope.region, path) else {
        return error(StatusCode::BAD_REQUEST, &format!("Orangery can't route AWS service {:?} yet", scope.service));
    };
    let Ok(body) = axum::body::to_bytes(body, MAX_BODY).await else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "request body over 64 MB: use multipart uploads");
    };
    // S3 streaming uploads come aws-chunked; send them as a plain body.
    let chunked = parts.headers.get("content-encoding").and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("aws-chunked"))
        || parts.headers.get("x-amz-content-sha256").and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("STREAMING-"));
    let (body, trailers) = if chunked {
        match decode_aws_chunked(&body) {
            Ok(decoded) => decoded,
            Err(e) => return error(StatusCode::BAD_REQUEST, &format!("bad aws-chunked body: {e}")),
        }
    } else {
        (body.to_vec(), vec![])
    };
    let target = parts.headers.get("x-amz-target").and_then(|v| v.to_str().ok());
    if let Some(action) = refused_action(&scope.service, parts.uri.query().unwrap_or(""), target, &body) {
        return error(
            StatusCode::FORBIDDEN,
            &format!(
                "Orangery doesn't forward {action} from a sandbox: it would hand the sandbox AWS credentials of its own. \
                 Use the profile's permissions through Orangery instead."
            ),
        );
    }
    // The CLI may take a moment (SSO, role chaining): off the async runtime.
    let creds = {
        let (p, profile) = (proxy.clone(), session.profile.clone());
        match tauri::async_runtime::spawn_blocking(move || p.credentials(&profile)).await {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => return error(StatusCode::BAD_GATEWAY, &e),
            Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        }
    };
    let query = parts.uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    let url = format!("https://{host}{path}{query}");
    let headers = forward_headers(&parts.headers, &host, &trailers);
    let signed = match sign(&parts.method, &url, &headers, &body, &scope, &creds) {
        Ok(h) => h,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, &format!("signing failed: {e}")),
    };
    let target = format!("{}{path}{query}", (proxy.upstream)(&host));
    let mut out = proxy.client.request(parts.method.clone(), &target).body(body);
    for (k, v) in &signed {
        if k != "host" {
            out = out.header(k.as_str(), v.as_str());
        }
    }
    let resp = match out.send().await {
        Ok(r) => r,
        Err(e) => return error(StatusCode::BAD_GATEWAY, &format!("AWS didn't answer: {e}")),
    };
    let mut builder = Response::builder().status(resp.status().as_u16());
    for (k, v) in resp.headers() {
        if !matches!(k.as_str(), "connection" | "transfer-encoding" | "keep-alive") {
            builder = builder.header(k.as_str(), v.as_bytes());
        }
    }
    builder.body(Body::from_stream(resp.bytes_stream())).unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}

/// The credential scope of a SigV4 `Authorization` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub akid: String,
    pub region: String,
    pub service: String,
}

/// `AWS4-HMAC-SHA256 Credential=AKID/20261214/eu-central-1/s3/aws4_request, …`
/// The AWS action a request asks for that hands out credentials, as
/// `service:Action`, or `None` if it may go through. Query APIs (STS, IAM)
/// name the action in the query string or the form body, JSON APIs in
/// `X-Amz-Target`; every place counts, so a request can't name a harmless
/// action in one and the real one in another. STS is allowlisted (only
/// `GetCallerIdentity`); elsewhere the credential-making actions are listed.
pub fn refused_action(service: &str, query: &str, target: Option<&str>, body: &[u8]) -> Option<String> {
    let mut actions: Vec<String> = form_urlencoded::parse(query.as_bytes())
        .chain(form_urlencoded::parse(body))
        .filter(|(k, _)| k == "Action")
        .map(|(_, v)| v.into_owned())
        .collect();
    actions.extend(target.and_then(|t| t.rsplit('.').next()).map(String::from));
    let refused: &[&str] = match service {
        "sts" => {
            let allowed = ["getcalleridentity"];
            if actions.is_empty() {
                return Some("sts:(no action)".into());
            }
            return actions.into_iter().find(|a| !allowed.contains(&a.to_ascii_lowercase().as_str())).map(|a| format!("sts:{a}"));
        }
        "iam" => &[
            "createaccesskey",
            "updateaccesskey",
            "createloginprofile",
            "updateloginprofile",
            "createservicespecificcredential",
            "resetservicespecificcredential",
            "uploadsshpublickey",
            "uploadsigningcertificate",
        ],
        "cognito-identity" => &["getcredentialsforidentity", "getopenidtoken", "getopenidtokenfordeveloperidentity"],
        "sso" | "sso-oauth" | "signin" => return Some(format!("{service}:{}", actions.first().map_or("*", |a| a))),
        _ => &[],
    };
    actions.into_iter().find(|a| refused.contains(&a.to_ascii_lowercase().as_str())).map(|a| format!("{service}:{a}"))
}

pub fn parse_authorization(header: &str) -> Option<Scope> {
    let rest = header.strip_prefix("AWS4-HMAC-SHA256 ")?;
    let credential = rest.split(',').map(str::trim).find_map(|p| p.strip_prefix("Credential="))?;
    let mut parts = credential.split('/');
    let (akid, _date, region, service, term) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let ok = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (term == "aws4_request" && parts.next().is_none() && ok(akid) && ok(region) && ok(service)).then(|| Scope {
        akid: akid.into(),
        region: region.into(),
        service: service.into(),
    })
}

/// The real endpoint for a signing service and region. Derived only from
/// the scope (and, for Bedrock, the path), so it is always an AWS host.
pub fn upstream_host(service: &str, region: &str, path: &str) -> Option<String> {
    let valid = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !valid(service) || !valid(region) {
        return None;
    }
    let suffix = if region.starts_with("cn-") { "amazonaws.com.cn" } else { "amazonaws.com" };
    Some(match service {
        // Global services, signed for us-east-1.
        "iam" | "route53" | "cloudfront" | "globalaccelerator" => format!("{service}.{suffix}"),
        "organizations" => format!("organizations.us-east-1.{suffix}"),
        "ecr" => format!("api.ecr.{region}.{suffix}"),
        // One signing name, several endpoints: the runtime API by its paths.
        "bedrock" if path.starts_with("/model/") || path.starts_with("/async-invoke") || path.contains("/apply") => {
            format!("bedrock-runtime.{region}.{suffix}")
        }
        // Hosts that name a resource (an API id, a domain): can't be derived.
        "execute-api" | "es" | "aoss" | "appsync" | "iotdata" => return None,
        _ => format!("{service}.{region}.{suffix}"),
    })
}

/// Headers sent on to AWS: the client's, minus what's re-signed or hop-by-hop,
/// plus checksum trailers moved into headers.
fn forward_headers(headers: &HeaderMap, host: &str, trailers: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = vec![("host".to_string(), host.to_string())];
    for (k, v) in headers {
        let name = k.as_str();
        let skip = matches!(
            name,
            "authorization" | "host" | "x-amz-date" | "x-amz-security-token" | "x-amz-content-sha256" | "content-length"
                | "connection" | "transfer-encoding" | "expect" | "keep-alive" | "te" | "upgrade" | "proxy-authorization"
                | "proxy-connection" | "x-amz-decoded-content-length" | "x-amz-trailer"
        );
        let Ok(value) = v.to_str() else { continue };
        if skip {
            continue;
        }
        if name == "content-encoding" {
            let rest: Vec<&str> = value.split(',').map(str::trim).filter(|e| *e != "aws-chunked").collect();
            if !rest.is_empty() {
                out.push((name.into(), rest.join(", ")));
            }
            continue;
        }
        out.push((name.into(), value.into()));
    }
    out.extend(trailers.iter().cloned());
    out
}

/// Signs with the real credentials; the headers to send, `authorization` included.
fn sign(
    method: &Method,
    url: &str,
    headers: &[(String, String)],
    body: &[u8],
    scope: &Scope,
    creds: &Credentials,
) -> Result<Vec<(String, String)>, String> {
    use aws_sigv4::http_request::{
        sign, PayloadChecksumKind, PercentEncodingMode, SignableBody, SignableRequest, SigningSettings,
        UriPathNormalizationMode,
    };
    let identity: aws_smithy_runtime_api::client::identity::Identity =
        aws_credential_types::Credentials::new(&creds.access_key, &creds.secret_key, creds.token.clone(), None, "orangery")
            .into();
    let mut settings = SigningSettings::default();
    if scope.service == "s3" {
        // S3 signs the path as sent and wants the payload hash header.
        settings.percent_encoding_mode = PercentEncodingMode::Single;
        settings.uri_path_normalization_mode = UriPathNormalizationMode::Disabled;
        settings.payload_checksum_kind = PayloadChecksumKind::XAmzSha256;
    }
    let params = aws_sigv4::sign::v4::SigningParams::builder()
        .identity(&identity)
        .region(&scope.region)
        .name(&scope.service)
        .time(SystemTime::now())
        .settings(settings)
        .build()
        .map_err(|e| e.to_string())?
        .into();
    let signable = SignableRequest::new(
        method.as_str(),
        url,
        headers.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        SignableBody::Bytes(body),
    )
    .map_err(|e| e.to_string())?;
    let (instructions, _) = sign(signable, &params).map_err(|e| e.to_string())?.into_parts();
    let mut req = axum::http::Request::builder().method(method.clone()).uri(url);
    for (k, v) in headers {
        req = req.header(k.as_str(), HeaderValue::from_str(v).map_err(|e| e.to_string())?);
    }
    let mut req = req.body(()).map_err(|e| e.to_string())?;
    instructions.apply_to_request_http1x(&mut req);
    Ok(req
        .headers()
        .iter()
        .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.as_str().to_owned(), v.to_owned())))
        .collect())
}

/// Decodes an `aws-chunked` body (signed or unsigned chunks, optional
/// trailers): the plain bytes and the trailer headers (e.g. checksums).
pub fn decode_aws_chunked(raw: &[u8]) -> Result<(Vec<u8>, Vec<(String, String)>), String> {
    let mut out = Vec::new();
    let mut at = 0;
    let line = |from: usize| -> Result<(&[u8], usize), String> {
        let end = raw[from..].windows(2).position(|w| w == b"\r\n").ok_or("missing CRLF")?;
        Ok((&raw[from..from + end], from + end + 2))
    };
    loop {
        let (header, next) = line(at)?;
        let header = std::str::from_utf8(header).map_err(|_| "chunk header isn't text")?;
        let size_hex = header.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16).map_err(|_| format!("bad chunk size {size_hex:?}"))?;
        at = next;
        if size == 0 {
            break;
        }
        if at + size + 2 > raw.len() || &raw[at + size..at + size + 2] != b"\r\n" {
            return Err("chunk shorter than its size".into());
        }
        out.extend_from_slice(&raw[at..at + size]);
        if out.len() > MAX_BODY {
            return Err("body over 64 MB".into());
        }
        at += size + 2;
    }
    // Trailers until an empty line (or the end).
    let mut trailers = vec![];
    while at < raw.len() {
        let (l, next) = line(at)?;
        at = next;
        if l.is_empty() {
            break;
        }
        let l = std::str::from_utf8(l).map_err(|_| "trailer isn't text")?;
        let Some((k, v)) = l.split_once(':') else { return Err(format!("bad trailer {l:?}")) };
        let k = k.trim().to_ascii_lowercase();
        // The trailer's own signature means nothing once re-signed.
        if k != "x-amz-trailer-signature" {
            trailers.push((k, v.trim().to_owned()));
        }
    }
    Ok((out, trailers))
}

/// The `aws` CLI: on PATH or where installers put it.
pub fn find_aws() -> Option<PathBuf> {
    #[cfg(windows)]
    let exe = "aws.exe";
    #[cfg(not(windows))]
    let exe = "aws";
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").iter().flat_map(std::env::split_paths).collect();
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    dirs.into_iter().map(|d| d.join(exe)).find(|p| p.is_file())
}

fn run_aws(args: &[&str]) -> Result<String, String> {
    let aws = find_aws().ok_or("the aws CLI isn't installed on this computer")?;
    let out = std::process::Command::new(aws)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() { Ok(text) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
}

/// The host profile's current credentials, as the AWS CLI resolves them.
fn export_credentials(profile: &str) -> Result<Credentials, String> {
    if !valid_profile(profile) {
        return Err(format!("bad AWS profile name {profile:?}"));
    }
    let json = run_aws(&["configure", "export-credentials", "--profile", profile, "--format", "process"]).map_err(|e| {
        format!("AWS profile {profile:?} on the host has no usable credentials (try `aws sso login --profile {profile}` there): {e}")
    })?;
    let v: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let get = |k: &str| v[k].as_str().map(str::to_owned);
    Ok(Credentials {
        access_key: get("AccessKeyId").ok_or("no AccessKeyId")?,
        secret_key: get("SecretAccessKey").ok_or("no SecretAccessKey")?,
        token: get("SessionToken"),
    })
}

/// The host's AWS profiles (`aws configure list-profiles`), for the settings.
pub fn list_profiles() -> Result<Vec<String>, String> {
    Ok(run_aws(&["configure", "list-profiles"])?.lines().map(str::trim).filter(|l| valid_profile(l)).map(str::to_owned).collect())
}

/// A profile name we pass to the CLI.
pub fn valid_profile(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('-')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@' | b'+'))
}

/// A region name (`eu-central-2`).
pub fn valid_region(region: &str) -> bool {
    !region.is_empty() && region.len() <= 32 && region.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A placeholder access key: `PWAK` and 16 random letters/digits.
pub fn new_akid() -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("OS random number generator");
    format!("PWAK{}", b.iter().map(|x| ABC[(x & 31) as usize] as char).collect::<String>())
}

pub fn is_akid(s: &str) -> bool {
    s.len() == 20 && s.starts_with("PWAK") && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// The sandbox's AWS config and credentials files (in its read-only folder):
/// Orangery's endpoint and path-style S3, and the placeholder key. With `None`,
/// files that say AWS isn't set up, so the paths always exist.
pub fn write_config(dir: &Path, access: Option<(&str, u16, &str)>) -> std::io::Result<()> {
    let (config, credentials) = match access {
        Some((akid, port, region)) => (
            format!(
                "# Written by Orangery. Requests go to Orangery on the host, which signs them\n\
                 # with the real credentials; the key below is a placeholder.\n\
                 [default]\nregion = {region}\nendpoint_url = http://host.docker.internal:{port}\n\
                 s3 =\n    addressing_style = path\n"
            ),
            format!("[default]\naws_access_key_id = {akid}\naws_secret_access_key = {PLACEHOLDER_SECRET}\n"),
        ),
        None => (
            "# Written by Orangery: AWS isn't set up for this profile.\n".into(),
            "# Written by Orangery: AWS isn't set up for this profile.\n".into(),
        ),
    };
    std::fs::write(dir.join("aws-config"), config)?;
    std::fs::write(dir.join("aws-credentials"), credentials)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_credential_scope() {
        let h = "AWS4-HMAC-SHA256 Credential=PWAKABCDEFGHIJKLMNOP/20261214/eu-central-1/sts/aws4_request, SignedHeaders=host;x-amz-date, Signature=abc";
        assert_eq!(
            parse_authorization(h),
            Some(Scope { akid: "PWAKABCDEFGHIJKLMNOP".into(), region: "eu-central-1".into(), service: "sts".into() })
        );
        for bad in [
            "",
            "AWS4-HMAC-SHA256 SignedHeaders=host",
            "AWS4-HMAC-SHA256 Credential=K/d/r/s/other",
            "AWS4-HMAC-SHA256 Credential=K/d/r/s/aws4_request/x",
            "AWS4-HMAC-SHA256 Credential=K/d/evil.com:443/s/aws4_request",
            "Bearer x",
        ] {
            assert_eq!(parse_authorization(bad), None, "{bad}");
        }
    }

    #[test]
    fn refuses_calls_that_hand_out_credentials() {
        let r = |svc, q, target, body: &str| refused_action(svc, q, target, body.as_bytes());
        assert_eq!(r("sts", "Action=GetCallerIdentity&Version=2011-06-15", None, ""), None);
        assert_eq!(r("sts", "", None, "Action=GetCallerIdentity&Version=2011-06-15"), None);
        assert_eq!(r("sts", "", None, "Action=GetSessionToken&DurationSeconds=129600").as_deref(), Some("sts:GetSessionToken"));
        assert_eq!(r("sts", "Action=AssumeRole&RoleArn=x", None, "").as_deref(), Some("sts:AssumeRole"));
        assert_eq!(r("sts", "Action=GetFederationToken", None, "").as_deref(), Some("sts:GetFederationToken"));
        // A harmless action in one place doesn't cover a real one in another.
        assert_eq!(r("sts", "Action=GetCallerIdentity", None, "Action=AssumeRole").as_deref(), Some("sts:AssumeRole"));
        assert_eq!(r("sts", "Action=GetCallerIdentity", Some("AWSSecurityTokenServiceV20110615.AssumeRole"), "").as_deref(), Some("sts:AssumeRole"));
        assert_eq!(r("sts", "Act%69on=AssumeRole", None, "").as_deref(), Some("sts:AssumeRole"), "percent-encoded names count too");
        assert_eq!(r("sts", "", None, "").as_deref(), Some("sts:(no action)"));
        assert_eq!(r("sts", "Action=assumerole", None, "").as_deref(), Some("sts:assumerole"));
        assert_eq!(r("iam", "", None, "Action=CreateAccessKey&UserName=me").as_deref(), Some("iam:CreateAccessKey"));
        assert_eq!(r("iam", "", None, "Action=ListUsers"), None);
        assert_eq!(
            r("cognito-identity", "", Some("AWSCognitoIdentityService.GetCredentialsForIdentity"), "{}").as_deref(),
            Some("cognito-identity:GetCredentialsForIdentity")
        );
        assert!(r("sso", "", None, "").is_some());
        assert_eq!(r("s3", "list-type=2", None, ""), None);
        assert_eq!(r("dynamodb", "", Some("DynamoDB_20120810.ListTables"), "{}"), None);
    }

    #[test]
    fn routes_only_to_aws_hosts() {
        assert_eq!(upstream_host("sts", "eu-central-1", "/").as_deref(), Some("sts.eu-central-1.amazonaws.com"));
        assert_eq!(upstream_host("s3", "eu-central-2", "/bucket/key").as_deref(), Some("s3.eu-central-2.amazonaws.com"));
        assert_eq!(upstream_host("iam", "us-east-1", "/").as_deref(), Some("iam.amazonaws.com"));
        assert_eq!(upstream_host("ecr", "eu-west-1", "/").as_deref(), Some("api.ecr.eu-west-1.amazonaws.com"));
        assert_eq!(upstream_host("bedrock", "us-east-1", "/model/x/invoke").as_deref(), Some("bedrock-runtime.us-east-1.amazonaws.com"));
        assert_eq!(upstream_host("bedrock", "us-east-1", "/foundation-models").as_deref(), Some("bedrock.us-east-1.amazonaws.com"));
        assert_eq!(upstream_host("s3", "cn-north-1", "/").as_deref(), Some("s3.cn-north-1.amazonaws.com.cn"));
        for (svc, region) in [("execute-api", "eu-west-1"), ("s3", "evil.com#"), ("S3", "eu-west-1"), ("s3", ""), ("a.b", "eu-west-1")] {
            assert_eq!(upstream_host(svc, region, "/"), None, "{svc} {region}");
        }
    }

    #[test]
    fn decodes_signed_and_unsigned_aws_chunked_bodies_with_trailers() {
        let signed = b"5;chunk-signature=aa\r\nhello\r\n6;chunk-signature=bb\r\n world\r\n0;chunk-signature=cc\r\n\r\n";
        assert_eq!(decode_aws_chunked(signed).unwrap(), (b"hello world".to_vec(), vec![]));
        let trailer = b"3\r\nabc\r\n0\r\nx-amz-checksum-crc32:NSRBwg==\r\nx-amz-trailer-signature:ff\r\n\r\n";
        assert_eq!(
            decode_aws_chunked(trailer).unwrap(),
            (b"abc".to_vec(), vec![("x-amz-checksum-crc32".into(), "NSRBwg==".into())])
        );
        for bad in [&b"zz\r\nabc\r\n0\r\n"[..], b"5\r\nab\r\n0\r\n", b"3\r\nabc", b"3\r\nabcX\r\n"] {
            assert!(decode_aws_chunked(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn forwards_headers_without_auth_hop_by_hop_or_chunking() {
        let mut h = HeaderMap::new();
        for (k, v) in [
            ("authorization", "AWS4-HMAC-SHA256 x"),
            ("host", "host.docker.internal:1234"),
            ("x-amz-date", "20261214T000000Z"),
            ("x-amz-content-sha256", "STREAMING-UNSIGNED-PAYLOAD-TRAILER"),
            ("x-amz-security-token", "fake"),
            ("content-encoding", "aws-chunked, gzip"),
            ("x-amz-decoded-content-length", "3"),
            ("content-type", "application/x-amz-json-1.0"),
            ("x-amz-target", "DynamoDB_20120810.ListTables"),
        ] {
            h.insert(k, HeaderValue::from_static(v));
        }
        let out = forward_headers(&h, "dynamodb.eu-west-1.amazonaws.com", &[("x-amz-checksum-crc32".into(), "x".into())]);
        assert_eq!(
            out,
            [
                ("host".to_string(), "dynamodb.eu-west-1.amazonaws.com".to_string()),
                ("content-encoding".into(), "gzip".into()),
                ("content-type".into(), "application/x-amz-json-1.0".into()),
                ("x-amz-target".into(), "DynamoDB_20120810.ListTables".into()),
                ("x-amz-checksum-crc32".into(), "x".into()),
            ]
        );
    }

    #[test]
    fn signs_with_the_real_key_and_session_token() {
        let creds = Credentials { access_key: "AKIAREALKEY".into(), secret_key: "real".into(), token: Some("TOKEN".into()) };
        let scope = Scope { akid: "PWAK".into(), region: "eu-central-1".into(), service: "s3".into() };
        let headers = vec![("host".to_string(), "s3.eu-central-1.amazonaws.com".to_string())];
        let signed = sign(&Method::GET, "https://s3.eu-central-1.amazonaws.com/b/k", &headers, b"", &scope, &creds).unwrap();
        let get = |k: &str| signed.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let auth = get("authorization").unwrap();
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIAREALKEY/"), "{auth}");
        assert!(auth.contains("/eu-central-1/s3/aws4_request"));
        assert_eq!(get("x-amz-security-token").as_deref(), Some("TOKEN"));
        assert_eq!(
            get("x-amz-content-sha256").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
            "S3 gets the payload hash"
        );
        assert!(get("x-amz-date").is_some());
    }

    #[test]
    fn placeholder_keys_and_names() {
        let k = new_akid();
        assert!(is_akid(&k), "{k}");
        assert_ne!(new_akid(), k);
        assert!(!is_akid("AKIAIOSFODNN7EXAMPLE"));
        assert!(valid_profile("bafu-agent-test") && valid_profile("DeveloperAccess-666839000341"));
        assert!(!valid_profile("") && !valid_profile("--debug") && !valid_profile("a b") && !valid_profile("a;b"));
        assert!(valid_region("eu-central-2") && !valid_region("eu central") && !valid_region("EU"));
    }

    #[test]
    fn writes_config_and_credentials_files() {
        let tmp = tempfile::tempdir().unwrap();
        write_config(tmp.path(), Some(("PWAKABCDEFGHIJKLMNOP", 4321, "eu-central-2"))).unwrap();
        let config = std::fs::read_to_string(tmp.path().join("aws-config")).unwrap();
        assert!(config.contains("endpoint_url = http://host.docker.internal:4321"));
        assert!(config.contains("region = eu-central-2") && config.contains("addressing_style = path"));
        let creds = std::fs::read_to_string(tmp.path().join("aws-credentials")).unwrap();
        assert!(creds.contains("aws_access_key_id = PWAKABCDEFGHIJKLMNOP") && creds.contains(PLACEHOLDER_SECRET));
        write_config(tmp.path(), None).unwrap();
        assert!(!std::fs::read_to_string(tmp.path().join("aws-credentials")).unwrap().contains("aws_access_key_id"));
    }

    /// The whole proxy against a fake AWS: it routes by scope, swaps the
    /// signature and key, and refuses unknown keys.
    #[test]
    fn proxies_with_the_real_signature_to_the_derived_host() {
        let seen: Arc<Mutex<Vec<(String, HashMap<String, String>, Vec<u8>)>>> = Arc::default();
        let fake = {
            let seen = seen.clone();
            let app = axum::Router::new().fallback(move |req: Request| {
                let seen = seen.clone();
                async move {
                    let (parts, body) = req.into_parts();
                    let headers = parts.headers.iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
                    let body = axum::body::to_bytes(body, 1 << 20).await.unwrap().to_vec();
                    seen.lock().unwrap().push((parts.uri.to_string(), headers, body));
                    (StatusCode::OK, "<GetCallerIdentityResult>real</GetCallerIdentityResult>")
                }
            });
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.set_nonblocking(true).unwrap();
            let port = l.local_addr().unwrap().port();
            tauri::async_runtime::spawn(async move { axum::serve(tokio::net::TcpListener::from_std(l).unwrap(), app).await.unwrap() });
            port
        };
        let hosts: Arc<Mutex<Vec<String>>> = Arc::default();
        let proxy = Arc::new(Proxy {
            exporter: Box::new(|p| {
                assert_eq!(p, "agent-role");
                Ok(Credentials { access_key: "AKIAREAL".into(), secret_key: "s".into(), token: Some("TOK".into()) })
            }),
            upstream: {
                let hosts = hosts.clone();
                Box::new(move |host| {
                    hosts.lock().unwrap().push(host.to_owned());
                    format!("http://127.0.0.1:{fake}")
                })
            },
            ..Proxy::default()
        });
        proxy.register("PWAKABCDEFGHIJKLMNOP", Session { profile: "agent-role".into(), region: "eu-central-1".into(), sandbox: "orangery-x".into() });
        let port = serve(proxy.clone()).unwrap();
        let post = |akid: &str, body: &'static str| {
            let auth = format!("AWS4-HMAC-SHA256 Credential={akid}/20261214/eu-central-1/sts/aws4_request, SignedHeaders=host, Signature=00");
            tauri::async_runtime::block_on(async move {
                let r = reqwest::Client::new()
                    .post(format!("http://127.0.0.1:{port}/?Action=GetCallerIdentity&Version=2011-06-15"))
                    .header("authorization", auth)
                    .header("x-amz-security-token", "placeholder-token")
                    .body(body)
                    .send()
                    .await
                    .unwrap();
                (r.status().as_u16(), r.text().await.unwrap())
            })
        };
        let (status, text) = post("PWAKABCDEFGHIJKLMNOP", "a=1");
        assert_eq!((status, text.as_str()), (200, "<GetCallerIdentityResult>real</GetCallerIdentityResult>"));
        assert_eq!(*hosts.lock().unwrap(), ["sts.eu-central-1.amazonaws.com"]);
        let seen = seen.lock().unwrap();
        let (uri, headers, body) = &seen[0];
        assert_eq!(uri, "/?Action=GetCallerIdentity&Version=2011-06-15");
        assert!(headers["authorization"].starts_with("AWS4-HMAC-SHA256 Credential=AKIAREAL/"), "{}", headers["authorization"]);
        assert_eq!(headers["x-amz-security-token"], "TOK", "the real session token, not the sandbox's");
        assert_eq!(body, b"a=1");
        drop(seen);
        let (status, text) = post("PWAKUNKNOWNUNKNOWN00", "");
        assert_eq!(status, 403);
        assert!(text.contains("unknown access key"));
        // A call that would hand out credentials never reaches AWS.
        let (status, text) = post("PWAKABCDEFGHIJKLMNOP", "Action=GetSessionToken&DurationSeconds=129600");
        assert_eq!(status, 403);
        assert!(text.contains("doesn't forward sts:GetSessionToken"), "{text}");
        assert_eq!(hosts.lock().unwrap().len(), 1, "nothing more went upstream");
    }
}
