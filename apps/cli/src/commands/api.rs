use std::fs;
use std::io::{self, Read};
use std::ops::ControlFlow;

use clap::Args;
use reqwest::Method;
use serde_json::{json, Map, Value};

use crate::client::Client;
use crate::error::{CliError, CliResult};
use crate::openapi;
use crate::output::{render_table, OutputConfig, OutputMode};
use crate::sse::{self, SseItem, SseStreamOptions, StreamNotification};

#[derive(Debug, Args)]
pub struct ApiArgs {
    /// Optional HTTP method (GET, POST, PUT, PATCH, DELETE) or path if method omitted
    pub first: Option<String>,
    /// Endpoint path when HTTP method is provided as first positional arg
    pub second: Option<String>,
    /// String body field (-f key=value)
    #[arg(short = 'f', long = "field")]
    pub fields_str: Vec<String>,
    /// Typed JSON body field (-F key=json)
    #[arg(short = 'F', long = "raw-field")]
    pub fields_json: Vec<String>,
    /// Read JSON body from file path or '-' for stdin
    #[arg(long)]
    pub input: Option<String>,
    /// Query parameter (-Q key=value / --query key=value)
    #[arg(short = 'Q', long = "query")]
    pub query: Vec<String>,
    /// Custom HTTP header (-H 'Name: Value')
    #[arg(short = 'H', long = "header")]
    pub headers: Vec<String>,
    /// Explicit idempotency key or 'auto'
    #[arg(long)]
    pub idempotency_key: Option<String>,
    /// Stream endpoint as SSE
    #[arg(long)]
    pub sse: bool,
    /// List all offline OpenAPI endpoints
    #[arg(long)]
    pub list: bool,
    /// Describe matching OpenAPI endpoints offline without calling the router
    #[arg(long)]
    pub describe: bool,
    /// Filter --list by OpenAPI tag
    #[arg(long)]
    pub tag: Option<String>,
}

pub fn run_api_offline(out: &OutputConfig, args: &ApiArgs) -> CliResult<()> {
    if args.list {
        return run_list(out, args.tag.as_deref());
    }
    let (_, path) = resolve_method_and_path(args)?;
    run_describe(out, &path)
}

pub async fn run_api(client: &Client, out: &OutputConfig, args: ApiArgs) -> CliResult<()> {
    if args.list || args.describe {
        return run_api_offline(out, &args);
    }

    let (method_opt, path) = resolve_method_and_path(&args)?;
    let body = build_request_body(&args)?;
    let method_str =
        method_opt.unwrap_or_else(|| if body.is_some() { "POST" } else { "GET" }.into());
    let method = Method::from_bytes(method_str.as_bytes())
        .map_err(|e| CliError::Usage(format!("invalid HTTP method '{method_str}': {e}")))?;

    let query = parse_kv_pairs(&args.query, '=')?;
    let headers = parse_kv_pairs(&args.headers, ':')?;
    let risk = (!matches!(method, Method::GET | Method::HEAD))
        .then_some("Raw API mutation via `linklan api`");
    if client.dry_run_if(out, method.as_str(), &path, body.clone(), risk)? {
        return Ok(());
    }

    if args.sse || path == "/api/events" {
        let opts = SseStreamOptions {
            path,
            reconnect: true,
            ..Default::default()
        };
        sse::stream_events(client, opts, |notif| {
            if let StreamNotification::Item(SseItem::Event { data, .. }) = notif {
                println!("{data}");
            }
            ControlFlow::Continue(())
        })
        .await?;
        return Ok(());
    }

    if method != Method::GET && method != Method::HEAD {
        if let Some(spec) = openapi::find_endpoint(method.as_str(), &path) {
            if !spec.idempotent {
                client.guard_destructive(
                    out,
                    format!("{} {}", method.as_str(), path),
                    format!("Non-idempotent API operation ({})", spec.summary),
                )?;
            }
        }
    }

    let resp = client
        .raw_request(
            method,
            &path,
            &query,
            body.as_ref(),
            args.idempotency_key.as_deref(),
            &headers,
        )
        .await?;

    if resp.body.is_empty() {
        if out.mode == OutputMode::Json {
            println!("{}", json!({ "status": resp.status, "empty": true }));
        } else if !out.quiet {
            println!("HTTP {}", resp.status);
        }
        return Ok(());
    }
    if let Ok(val) = serde_json::from_slice::<Value>(&resp.body) {
        return out.emit_value(&val);
    }
    println!("{}", String::from_utf8_lossy(&resp.body));
    Ok(())
}

fn run_list(out: &OutputConfig, tag_filter: Option<&str>) -> CliResult<()> {
    let eps: Vec<_> = openapi::all_endpoints()
        .iter()
        .filter(|e| tag_filter.is_none_or(|t| e.tag.eq_ignore_ascii_case(t)))
        .collect();
    let json_val = Value::Array(
        eps.iter()
            .map(|e| {
                json!({
                    "method": e.method, "path": e.path, "tag": e.tag,
                    "operation_id": e.operation_id, "idempotent": e.idempotent,
                    "idempotency_header": e.idempotency_header.header_name(),
                    "deprecated": e.deprecated, "summary": e.summary,
                })
            })
            .collect(),
    );
    out.emit_data(&json_val, |_| {
        let rows: Vec<Vec<String>> = eps
            .iter()
            .map(|e| {
                vec![
                    e.method.into(),
                    e.path.into(),
                    e.tag.into(),
                    e.idempotency_header.header_name().unwrap_or("-").into(),
                    e.summary.into(),
                ]
            })
            .collect();
        render_table(
            &["METHOD", "PATH", "TAG", "IDEMPOTENCY", "SUMMARY"],
            &rows,
            out.no_color,
        )
    })
}

fn run_describe(out: &OutputConfig, path: &str) -> CliResult<()> {
    let matches = openapi::find_endpoints_by_path(path);
    if matches.is_empty() {
        return Err(CliError::Usage(format!(
            "no OpenAPI endpoint matched '{path}'; run `linklan api --list` to inspect available paths"
        )));
    }
    let doc = Value::Array(
        matches
            .iter()
            .map(|e| {
                json!({
                    "method": e.method, "path": e.path, "operation_id": e.operation_id,
                    "tag": e.tag, "summary": e.summary, "idempotent": e.idempotent,
                    "idempotency_header": e.idempotency_header.header_name(),
                    "idempotency_required": e.idempotency_header.is_required(),
                    "has_body": e.has_body, "deprecated": e.deprecated,
                })
            })
            .collect(),
    );
    out.emit_value(&doc)
}

fn resolve_method_and_path(args: &ApiArgs) -> CliResult<(Option<String>, String)> {
    match (&args.first, &args.second) {
        (Some(a), Some(b)) => Ok((Some(a.to_ascii_uppercase()), openapi::normalize_path(b))),
        (Some(a), None) => {
            let upper = a.to_ascii_uppercase();
            if matches!(
                upper.as_str(),
                "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD"
            ) {
                return Err(CliError::Usage(format!(
                    "missing endpoint path after HTTP method '{upper}'"
                )));
            }
            Ok((None, openapi::normalize_path(a)))
        }
        (None, _) => Err(CliError::Usage(
            "expected an endpoint path (e.g. `linklan api /api/status`) or `--list`".into(),
        )),
    }
}

fn build_request_body(args: &ApiArgs) -> CliResult<Option<Value>> {
    if let Some(input) = &args.input {
        let raw = if input == "-" {
            let mut buf = String::new();
            io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| CliError::Usage(format!("failed reading stdin body: {e}")))?;
            buf
        } else {
            fs::read_to_string(input)
                .map_err(|e| CliError::Usage(format!("failed reading input file '{input}': {e}")))?
        };
        return serde_json::from_str(&raw)
            .map(Some)
            .map_err(|e| CliError::Usage(format!("invalid JSON input: {e}")));
    }
    if args.fields_str.is_empty() && args.fields_json.is_empty() {
        return Ok(None);
    }
    let mut obj = Map::new();
    for pair in &args.fields_str {
        let (k, v) = pair
            .split_once('=')
            .ok_or_else(|| CliError::Usage(format!("expected -f key=value, got '{pair}'")))?;
        obj.insert(k.trim().to_string(), Value::String(v.to_string()));
    }
    for pair in &args.fields_json {
        let (k, v) = pair
            .split_once('=')
            .ok_or_else(|| CliError::Usage(format!("expected -F key=json, got '{pair}'")))?;
        obj.insert(
            k.trim().to_string(),
            serde_json::from_str(v).unwrap_or_else(|_| Value::String(v.to_string())),
        );
    }
    Ok(Some(Value::Object(obj)))
}

fn parse_kv_pairs(items: &[String], sep: char) -> CliResult<Vec<(String, String)>> {
    items
        .iter()
        .map(|raw| {
            raw.split_once(sep)
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .ok_or_else(|| CliError::Usage(format!("expected key{sep}value, got '{raw}'")))
        })
        .collect()
}
