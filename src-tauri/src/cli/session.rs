//! Session commands: they reach the running app through its MCP server, with
//! this session's token.

use std::io::Read;
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use std::io::Write;

use serde_json::{Value, json};

use super::{Env, Error, Result, failed, usage};

// --- Session commands --------------------------------------------------

pub(super) fn open(args: &[String], env: &Env, out: &mut dyn Write) -> Result {
    let mut diff = false;
    let mut spec = None;
    for a in args {
        match a.as_str() {
            "--diff" => diff = true,
            s if s.starts_with("--") => return usage(format!("unknown option {s:?}")),
            s if spec.is_none() => spec = Some(s),
            s => return usage(format!("unexpected argument {s:?}")),
        }
    }
    let Some(spec) = spec else { return usage("open needs a path") };
    let (path, line, end) = split_lines(spec, &env.cwd)?;
    let path = env.cwd.join(path);
    let mut args = json!({ "path": path.to_string_lossy(), "diff": diff });
    if let Some(line) = line {
        args["line"] = json!(line);
        args["end_line"] = json!(end.unwrap_or(line));
    }
    let text = call_tool(env, "open_file", args)?;
    writeln!(out, "{text}").map_err(|e| Error::Failed(e.to_string()))
}

/// `file.rs:10` or `file.rs:10-20` → path and lines. A path that exists as
/// written is taken whole, so names containing `:` still open.
pub(super) fn split_lines(spec: &str, cwd: &Path) -> Result<(String, Option<u32>, Option<u32>)> {
    let whole = (spec.to_owned(), None, None);
    if cwd.join(spec).exists() {
        return Ok(whole);
    }
    let Some((path, lines)) = spec.rsplit_once(':') else { return Ok(whole) };
    let num =
        |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u32>().ok()).flatten();
    let (start, end) = match lines.split_once('-') {
        Some((a, b)) => (num(a), num(b)),
        None => (num(lines), num(lines)),
    };
    match (start, end) {
        (Some(s), Some(e)) if s >= 1 && e >= s && !path.is_empty() => Ok((path.to_owned(), Some(s), Some(e))),
        (Some(_), Some(_)) => usage(format!("bad line range in {spec:?}")),
        // Not a line suffix (e.g. `C:\file` on Windows): the whole thing is the path.
        _ => Ok(whole),
    }
}

/// `orangery edit [--wait] <path>`: what `$EDITOR` runs in Orangery sessions.
pub(super) fn edit(args: &[String], env: &Env) -> Result {
    let mut wait = false;
    let mut path = None;
    for a in args {
        match a.as_str() {
            "--wait" | "-w" => wait = true,
            // Editors are often called as `$EDITOR +12 file`; the line is ignored.
            s if s.starts_with('+') && s[1..].bytes().all(|b| b.is_ascii_digit()) => {}
            s if s.starts_with('-') => return usage(format!("unknown option {s:?}")),
            s if path.is_none() => path = Some(s),
            s => return usage(format!("edit takes one file, not also {s:?}")),
        }
    }
    let Some(path) = path else { return usage("edit needs a file") };
    let path = env.cwd.join(path);
    if !path.is_file() {
        return failed(format!("no such file: {}", path.display()));
    }
    let body = json!({ "path": path.to_string_lossy(), "wait": wait });
    let timeout = if wait { None } else { Some(Duration::from_secs(15)) };
    let (code, reply) = post_with(env, "/edit", &body, timeout)?;
    match code {
        204 => Ok(()),
        _ => failed(format!("Orangery answered {code}: {}", reply.trim())),
    }
}

/// An agent's hook reporting the conversation its tab now runs (Claude's
/// SessionStart hook, which Orangery adds to Claude's settings): the JSON on
/// stdin names it; it goes into the tab's file, which a restart resumes.
/// Never fails: a hook must not get in the agent's way.
pub(super) fn conversation(env: &Env) -> Result {
    let input = match &env.input {
        Some(s) => s.clone(),
        None => {
            let mut s = String::new();
            let _ = std::io::Read::take(std::io::stdin(), 1 << 16).read_to_string(&mut s);
            s
        }
    };
    if let (Some(id), Some(dir), Some(tab)) =
        (crate::agents::conversation_from_hook(&input), &env.config_dir, &env.tab_id)
    {
        let _ = crate::agents::record_conversation(dir, tab, &id);
    }
    Ok(())
}

pub(super) fn status(args: &[String], env: &Env) -> Result {
    let Some((state, message)) = args.split_first() else { return usage("status needs busy, idle or attention") };
    if !matches!(state.as_str(), "busy" | "idle" | "attention") {
        return usage(format!("status must be busy, idle or attention, not {state:?}"));
    }
    let mut body = json!({ "state": state });
    if !message.is_empty() {
        body["message"] = json!(message.join(" "));
    }
    let (code, reply) = post(env, "/status", &body)?;
    match code {
        204 => Ok(()),
        _ => failed(format!("Orangery answered {code}: {}", reply.trim())),
    }
}

/// Calls one of the MCP server's tools and returns its text.
pub(super) fn call_tool(env: &Env, name: &str, arguments: Value) -> Result<String> {
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } });
    let (code, reply) = post(env, "/mcp", &msg)?;
    if code != 200 {
        return failed(format!("Orangery answered {code}: {}", reply.trim()));
    }
    let reply: Value = serde_json::from_str(&reply).map_err(|e| Error::Failed(format!("bad reply: {e}")))?;
    if let Some(e) = reply.get("error") {
        return failed(e["message"].as_str().unwrap_or("unknown error").to_owned());
    }
    let result = &reply["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or("").to_owned();
    if result["isError"] == true { failed(text) } else { Ok(text) }
}

/// POSTs JSON to the running app; only ever to localhost.
pub(super) fn post(env: &Env, path: &str, body: &Value) -> Result<(u16, String)> {
    post_with(env, path, body, Some(Duration::from_secs(15)))
}

/// `post` with a read timeout; `None` waits as long as the app takes.
pub(super) fn post_with(env: &Env, path: &str, body: &Value, timeout: Option<Duration>) -> Result<(u16, String)> {
    let (Some(url), Some(token)) = (&env.url, &env.token) else {
        return failed("not inside a Orangery session (ORANGERY_MCP_URL and ORANGERY_MCP_TOKEN are not set)");
    };
    let addr = url.strip_prefix("http://").and_then(|r| r.split('/').next()).unwrap_or("");
    let host = addr.rsplit_once(':').map_or("", |(h, _)| h);
    if !matches!(host, "127.0.0.1" | "localhost") {
        return failed(format!("ORANGERY_MCP_URL must point to this machine, not {url:?}"));
    }
    let unreachable =
        |e: std::io::Error| Error::Failed(format!("Orangery isn't reachable at {addr} ({e}); is it still running?"));
    let mut stream = TcpStream::connect(addr).map_err(unreachable)?;
    stream.set_read_timeout(timeout).map_err(unreachable)?;
    let body = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).map_err(unreachable)?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(unreachable)?;
    let raw = String::from_utf8_lossy(&raw);
    let (head, reply) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let code = head.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    if code == 401 {
        return failed("Orangery doesn't know this session's token (was the app restarted? Open a new tab)");
    }
    Ok((code, reply.to_owned()))
}
