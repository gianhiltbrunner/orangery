use super::*;
use config::Key;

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
    assert_eq!(
        r("sts", "", None, "Action=GetSessionToken&DurationSeconds=129600").as_deref(),
        Some("sts:GetSessionToken")
    );
    assert_eq!(r("sts", "Action=AssumeRole&RoleArn=x", None, "").as_deref(), Some("sts:AssumeRole"));
    assert_eq!(r("sts", "Action=GetFederationToken", None, "").as_deref(), Some("sts:GetFederationToken"));
    // A harmless action in one place doesn't cover a real one in another.
    assert_eq!(r("sts", "Action=GetCallerIdentity", None, "Action=AssumeRole").as_deref(), Some("sts:AssumeRole"));
    assert_eq!(
        r("sts", "Action=GetCallerIdentity", Some("AWSSecurityTokenServiceV20110615.AssumeRole"), "").as_deref(),
        Some("sts:AssumeRole")
    );
    assert_eq!(
        r("sts", "Act%69on=AssumeRole", None, "").as_deref(),
        Some("sts:AssumeRole"),
        "percent-encoded names count too"
    );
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
    assert_eq!(
        upstream_host("bedrock", "us-east-1", "/model/x/invoke").as_deref(),
        Some("bedrock-runtime.us-east-1.amazonaws.com")
    );
    assert_eq!(
        upstream_host("bedrock", "us-east-1", "/foundation-models").as_deref(),
        Some("bedrock.us-east-1.amazonaws.com")
    );
    assert_eq!(upstream_host("s3", "cn-north-1", "/").as_deref(), Some("s3.cn-north-1.amazonaws.com.cn"));
    for (svc, region) in
        [("execute-api", "eu-west-1"), ("s3", "evil.com#"), ("S3", "eu-west-1"), ("s3", ""), ("a.b", "eu-west-1")]
    {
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
    let creds =
        Credentials { access_key: "AKIAREALKEY".into(), secret_key: "real".into(), token: Some("TOKEN".into()) };
    let scope = Scope { akid: "PWAK".into(), region: "eu-central-1".into(), service: "s3".into() };
    let headers = vec![("host".to_string(), "s3.eu-central-1.amazonaws.com".to_string())];
    let signed =
        sign(&Method::GET, "https://s3.eu-central-1.amazonaws.com/b/k", &headers, b"", &scope, &creds).unwrap();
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

fn key(profile: &str, region: &str, akid: &str) -> Key {
    Key { profile: profile.into(), region: region.into(), akid: akid.into() }
}

#[test]
fn writes_a_section_per_profile_and_the_default() {
    let tmp = tempfile::tempdir().unwrap();
    let access = Access {
        port: 4321,
        keys: vec![
            key("dev-role", "eu-central-2", "PWAKAAAAAAAAAAAAAAAA"),
            key("prod.read", "us-east-1", "PWAKBBBBBBBBBBBBBBBB"),
        ],
        default: "prod.read".into(),
    };
    write_config(tmp.path(), Some(&access)).unwrap();
    let config = std::fs::read_to_string(tmp.path().join("aws-config")).unwrap();
    let section = |text: &str, name: &str| {
        let start = text.find(&format!("[{name}]\n")).unwrap_or_else(|| panic!("no [{name}] in\n{text}"));
        text[start..].split("\n\n").next().unwrap().to_owned()
    };
    let endpoint = "endpoint_url = http://host.docker.internal:4321";
    for (name, region) in
        [("default", "us-east-1"), ("profile dev-role", "eu-central-2"), ("profile prod.read", "us-east-1")]
    {
        let s = section(&config, name);
        assert!(s.contains(&format!("region = {region}")) && s.contains(endpoint), "{s}");
        assert!(s.contains("addressing_style = path"), "{s}");
    }
    let creds = std::fs::read_to_string(tmp.path().join("aws-credentials")).unwrap();
    for (name, akid) in [
        ("default", "PWAKBBBBBBBBBBBBBBBB"),
        ("dev-role", "PWAKAAAAAAAAAAAAAAAA"),
        ("prod.read", "PWAKBBBBBBBBBBBBBBBB"),
    ] {
        let s = section(&creds, name);
        assert!(s.contains(&format!("aws_access_key_id = {akid}")) && s.contains(PLACEHOLDER_SECRET), "{s}");
    }
    assert_eq!(creds.matches("aws_access_key_id").count(), 3);
    // A profile named `default` is the `[default]` section, not a second one.
    let only =
        Access { port: 1, keys: vec![key("default", "eu-west-1", "PWAKCCCCCCCCCCCCCCCC")], default: "default".into() };
    write_config(tmp.path(), Some(&only)).unwrap();
    let config = std::fs::read_to_string(tmp.path().join("aws-config")).unwrap();
    assert!(config.contains("[default]") && !config.contains("[profile default]"), "{config}");
    // A bad name never becomes a section, whatever reaches this.
    let bad =
        Access { port: 1, keys: vec![key("x]\n[evil", "eu-west-1", "PWAKCCCCCCCCCCCCCCCC")], default: "x".into() };
    write_config(tmp.path(), Some(&bad)).unwrap();
    assert!(!std::fs::read_to_string(tmp.path().join("aws-config")).unwrap().contains("evil"));
    write_config(tmp.path(), None).unwrap();
    assert!(!std::fs::read_to_string(tmp.path().join("aws-credentials")).unwrap().contains("aws_access_key_id"));
}

#[test]
fn checks_the_profile_list_and_picks_the_default() {
    let list = |v: &[(&str, &str)]| v.iter().map(|(p, r)| (p.to_string(), r.to_string())).collect::<Vec<_>>();
    let ok = list(&[("dev", "eu-west-1"), ("prod", "us-east-1")]);
    assert_eq!(checked(&ok, "prod").unwrap().1, "prod");
    assert_eq!(checked(&ok, "").unwrap().1, "dev", "empty: the first");
    assert_eq!(checked(&ok, "gone").unwrap().1, "dev", "not listed: the first");
    assert_eq!(checked(&list(&[("dev", "eu-west-1"), ("default", "us-east-1")]), "dev").unwrap().1, "default");
    for bad in [
        list(&[]),
        list(&[("--debug", "eu-west-1")]),
        list(&[("a b", "eu-west-1")]),
        list(&[("x]", "eu-west-1")]),
        list(&[("dev", "EU WEST")]),
        list(&[("dev", "")]),
        list(&[("dev", "eu-west-1"), ("dev", "us-east-1")]),
        (0..=MAX_PROFILES).map(|i| (format!("p{i}"), "eu-west-1".to_string())).collect(),
    ] {
        assert_eq!(checked(&bad, ""), None, "{bad:?}");
    }
    assert!(
        checked(&(0..MAX_PROFILES).map(|i| (format!("p{i}"), "eu-west-1".into())).collect::<Vec<_>>(), "").is_some()
    );
}

#[test]
fn keeps_a_tabs_keys_across_restarts() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("tab");
    let list = |v: &[&str]| v.iter().map(|p| (p.to_string(), "eu-west-1".to_string())).collect::<Vec<_>>();
    // A tab from before several profiles keeps its one key for the default.
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("aws-akid"), "PWAKOLDOLDOLDOLDOLD2\n").unwrap();
    let first = tab_keys(&dir, &list(&["dev", "prod"]), "prod");
    assert_eq!(first[1].akid, "PWAKOLDOLDOLDOLDOLD2");
    assert!(is_akid(&first[0].akid) && first[0].akid != first[1].akid);
    let again = tab_keys(&dir, &list(&["dev", "prod"]), "prod");
    assert_eq!(again, first, "the same keys after a restart");
    // A profile taken off and put back gets a new key; the rest keep theirs.
    let fewer = tab_keys(&dir, &list(&["prod"]), "prod");
    assert_eq!(fewer[0].akid, first[1].akid);
    let back = tab_keys(&dir, &list(&["prod", "dev"]), "prod");
    assert_eq!(back[0].akid, first[1].akid);
    assert_ne!(back[1].akid, first[0].akid);
    // A broken file means new keys, not an error.
    std::fs::write(dir.join("aws-keys.json"), "{\"dev\": \"not-a-key\", \"a b\": \"PWAKAAAAAAAAAAAAAAAA\"").unwrap();
    assert!(tab_keys(&dir, &list(&["dev"]), "dev").iter().all(|k| is_akid(&k.akid)));
}

#[test]
fn replaces_and_drops_all_of_a_sandboxs_keys() {
    let proxy = Proxy::default();
    let session =
        |p: &str, sandbox: &str| Session { profile: p.into(), region: "eu-west-1".into(), sandbox: sandbox.into() };
    let keys = |p: &Proxy| {
        let mut k: Vec<String> = p.sessions.lock().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    proxy.register_sandbox(
        "orangery-a",
        vec![("K1".into(), session("dev", "orangery-a")), ("K2".into(), session("prod", "orangery-a"))],
    );
    proxy.register_sandbox("orangery-b", vec![("K3".into(), session("dev", "orangery-b"))]);
    assert_eq!(keys(&proxy), ["K1", "K2", "K3"]);
    // Restarted with one profile fewer: its key stops working.
    proxy.register_sandbox("orangery-a", vec![("K1".into(), session("dev", "orangery-a"))]);
    assert_eq!(keys(&proxy), ["K1", "K3"]);
    // A session for another sandbox can't be slipped in.
    proxy.register_sandbox(
        "orangery-a",
        vec![("K1".into(), session("dev", "orangery-a")), ("K9".into(), session("dev", "orangery-b"))],
    );
    assert_eq!(keys(&proxy), ["K1", "K3"]);
    proxy.unregister_sandbox("orangery-a");
    assert_eq!(keys(&proxy), ["K3"]);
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
                let headers =
                    parts.headers.iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
                let body = axum::body::to_bytes(body, 1 << 20).await.unwrap().to_vec();
                seen.lock().unwrap().push((parts.uri.to_string(), headers, body));
                (StatusCode::OK, "<GetCallerIdentityResult>real</GetCallerIdentityResult>")
            }
        });
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        tauri::async_runtime::spawn(async move {
            axum::serve(tokio::net::TcpListener::from_std(l).unwrap(), app).await.unwrap()
        });
        port
    };
    let hosts: Arc<Mutex<Vec<String>>> = Arc::default();
    let proxy = Arc::new(Proxy {
        exporter: Box::new(|p| match p {
            "agent-role" => {
                Ok(Credentials { access_key: "AKIAREAL".into(), secret_key: "s".into(), token: Some("TOK".into()) })
            }
            "other-role" => Ok(Credentials { access_key: "AKIAOTHER".into(), secret_key: "o".into(), token: None }),
            _ => panic!("asked for {p}"),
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
    let session = |p: &str| Session { profile: p.into(), region: "eu-central-1".into(), sandbox: "orangery-x".into() };
    proxy.register_sandbox(
        "orangery-x",
        vec![
            ("PWAKABCDEFGHIJKLMNOP".into(), session("agent-role")),
            ("PWAKOTHEROTHEROTHER2".into(), session("other-role")),
        ],
    );
    let port = serve(proxy.clone()).unwrap();
    let post = |akid: &str, body: &'static str| {
        let auth = format!(
            "AWS4-HMAC-SHA256 Credential={akid}/20261214/eu-central-1/sts/aws4_request, SignedHeaders=host, Signature=00"
        );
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
    let first = seen.lock().unwrap();
    let (uri, headers, body) = &first[0];
    assert_eq!(uri, "/?Action=GetCallerIdentity&Version=2011-06-15");
    assert!(
        headers["authorization"].starts_with("AWS4-HMAC-SHA256 Credential=AKIAREAL/"),
        "{}",
        headers["authorization"]
    );
    assert_eq!(headers["x-amz-security-token"], "TOK", "the real session token, not the sandbox's");
    assert_eq!(body, b"a=1");
    drop(first);
    let (status, text) = post("PWAKUNKNOWNUNKNOWN00", "");
    assert_eq!(status, 403);
    assert!(text.contains("unknown access key"));
    // A call that would hand out credentials never reaches AWS.
    let (status, text) = post("PWAKABCDEFGHIJKLMNOP", "Action=GetSessionToken&DurationSeconds=129600");
    assert_eq!(status, 403);
    assert!(text.contains("doesn't forward sts:GetSessionToken"), "{text}");
    assert_eq!(hosts.lock().unwrap().len(), 1, "nothing more went upstream");
    // The tab's other key is signed as its own host profile.
    let (status, _) = post("PWAKOTHEROTHEROTHER2", "");
    assert_eq!(status, 200);
    let last = seen.lock().unwrap().last().unwrap().1.clone();
    let auth = &last["authorization"];
    assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIAOTHER/"), "{auth}");
    assert!(!last.contains_key("x-amz-security-token"), "no token from the other profile");
    // Dropped with its tab: neither key works any more.
    proxy.unregister_sandbox("orangery-x");
    for akid in ["PWAKABCDEFGHIJKLMNOP", "PWAKOTHEROTHEROTHER2"] {
        assert_eq!(post(akid, "").0, 403, "{akid}");
    }
    assert_eq!(seen.lock().unwrap().len(), 2);
}
