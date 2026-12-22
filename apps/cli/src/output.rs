use std::env;
use std::io::{self, IsTerminal, Write};

use qrcode::QrCode;
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::config::TransportKind;
use crate::error::{CliError, CliResult};
use crate::redact;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Human,
    Json,
    Plain,
}

#[derive(Debug, Clone)]
pub struct OutputConfig {
    pub mode: OutputMode,
    pub fields: Option<Vec<String>>,
    pub quiet: bool,
    pub reveal: bool,
    pub dry_run: bool,
    pub yes: bool,
    pub no_color: bool,
    pub is_tty: bool,
}

impl OutputConfig {
    pub fn from_global(global: &crate::commands::GlobalArgs) -> Self {
        let is_tty = io::stdout().is_terminal();
        let no_color = global.no_color
            || !is_tty
            || env::var_os("NO_COLOR").is_some()
            || matches!(env::var("TERM").ok().as_deref(), Some("dumb"));
        let mode = if global.json {
            OutputMode::Json
        } else if global.plain {
            OutputMode::Plain
        } else {
            OutputMode::Human
        };
        let fields = global
            .fields
            .as_deref()
            .map(|raw| {
                raw.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty());

        Self {
            mode,
            fields,
            quiet: global.quiet,
            reveal: global.reveal,
            dry_run: global.dry_run,
            yes: global.yes,
            no_color,
            is_tty,
        }
    }

    pub fn is_structured(&self) -> bool {
        self.mode != OutputMode::Human || self.fields.is_some()
    }

    pub fn emit_value(&self, value: &Value) -> CliResult<()> {
        let projected = match &self.fields {
            Some(fields) => project_fields(value, fields),
            None => value.clone(),
        };
        match self.mode {
            OutputMode::Plain => println!("{}", format_plain(&projected)),
            OutputMode::Json | OutputMode::Human => {
                let s = serde_json::to_string_pretty(&projected)
                    .map_err(|e| CliError::Server(format!("json encode failed: {e}")))?;
                println!("{s}");
            }
        }
        Ok(())
    }

    pub fn emit_data<T: Serialize>(
        &self,
        data: &T,
        human_fn: impl FnOnce(&T) -> String,
    ) -> CliResult<()> {
        if self.is_structured() {
            let val = serde_json::to_value(data)
                .map_err(|e| CliError::Server(format!("json serialize failed: {e}")))?;
            return self.emit_value(&val);
        }
        let rendered = human_fn(data);
        if !rendered.is_empty() {
            println!("{rendered}");
        }
        Ok(())
    }

    pub fn print_error(&self, err: &CliError) {
        if self.mode == OutputMode::Json {
            if let Ok(s) = serde_json::to_string(&err.to_error_json()) {
                eprintln!("{s}");
                return;
            }
        }
        eprintln!("error [{}]: {}", err.code(), err);
        if let Some(details) = err.details() {
            eprintln!("  hint: {details}");
        }
        if let Some(req_id) = err.request_id() {
            eprintln!("  request_id: {req_id}");
        }
    }

    pub fn paint(&self, ansi: &str, text: &str) -> String {
        if self.no_color {
            text.to_string()
        } else {
            format!("\x1b[{ansi}m{text}\x1b[0m")
        }
    }
}

#[derive(Debug, Clone)]
pub enum SafetyTier {
    SafeWrite,
    Destructive {
        action: String,
        blast_radius: String,
    },
    TypedConfirm {
        action: String,
        blast_radius: String,
        expected: String,
        flag_name: String,
    },
}

#[derive(Debug, Clone)]
pub struct DryRunPlan<'a> {
    pub base_url: &'a str,
    pub transport: TransportKind,
    pub method: &'a str,
    pub path: &'a str,
    pub payload: Option<Value>,
    pub idempotency_header: Option<&'a str>,
    pub blast_radius: Option<&'a str>,
}

pub fn emit_dry_run(out: &OutputConfig, plan: &DryRunPlan<'_>) -> CliResult<()> {
    let redacted_body = plan.payload.as_ref().map(redact::redact_json_value);
    let doc = json!({
        "dry_run": true,
        "target": plan.base_url,
        "transport": plan.transport.as_str(),
        "method": plan.method,
        "path": plan.path,
        "idempotency_header": plan.idempotency_header,
        "payload": redacted_body,
        "blast_radius": plan.blast_radius,
    });
    if out.mode != OutputMode::Human {
        return out.emit_value(&doc);
    }
    let mut lines = vec![
        out.paint("1;33", "[DRY RUN] No request sent"),
        format!(
            "  Target:    {} ({})",
            plan.base_url,
            plan.transport.as_str()
        ),
        format!("  Request:   {} {}", plan.method, plan.path),
    ];
    if let Some(hdr) = plan.idempotency_header {
        lines.push(format!("  Header:    {hdr}: <auto-uuid>"));
    }
    if let Some(body) = &redacted_body {
        lines.push(format!(
            "  Payload:   {}",
            serde_json::to_string(body).unwrap_or_default()
        ));
    }
    if let Some(risk) = plan.blast_radius {
        lines.push(format!("  Risk:      {risk}"));
    }
    println!("{}", lines.join("\n"));
    Ok(())
}

fn prompt_confirmation(header: &str, impact: &str, prompt: &str) -> CliResult<String> {
    eprintln!("{header}");
    eprintln!("  Impact: {impact}");
    eprint!("{prompt}");
    io::stderr().flush().ok();
    let mut input = String::new();
    io::stdin()
        .read_line(&mut input)
        .map_err(|e| CliError::Server(format!("failed reading confirmation: {e}")))?;
    Ok(input.trim().to_string())
}

pub fn confirm_guard(
    out: &OutputConfig,
    read_only_profile: bool,
    tier: &SafetyTier,
    explicit_typed_value: Option<&str>,
) -> CliResult<()> {
    if read_only_profile {
        return Err(CliError::GuardRefused(
            "active profile is read_only; mutating command refused".to_string(),
        ));
    }
    match tier {
        SafetyTier::SafeWrite => Ok(()),
        SafetyTier::Destructive {
            action,
            blast_radius,
        } => {
            if out.yes {
                return Ok(());
            }
            if !io::stdin().is_terminal() {
                return Err(CliError::GuardRefused(format!(
                    "refused destructive action '{action}' in non-interactive mode ({blast_radius}); re-run with --yes to confirm"
                )));
            }
            let reply = prompt_confirmation(
                &format!("WARNING: {action}"),
                blast_radius,
                "Proceed? [y/N]: ",
            )?;
            if reply.eq_ignore_ascii_case("y") || reply.eq_ignore_ascii_case("yes") {
                Ok(())
            } else {
                Err(CliError::GuardRefused(format!("cancelled '{action}'")))
            }
        }
        SafetyTier::TypedConfirm {
            action,
            blast_radius,
            expected,
            flag_name,
        } => {
            if let Some(provided) = explicit_typed_value {
                return if provided == expected {
                    Ok(())
                } else {
                    Err(CliError::GuardRefused(format!(
                        "{flag_name} value '{provided}' did not match required '{expected}'"
                    )))
                };
            }
            if !io::stdin().is_terminal() {
                return Err(CliError::GuardRefused(format!(
                    "refused high-risk action '{action}' in non-interactive mode ({blast_radius}); pass {flag_name} {expected}"
                )));
            }
            let reply = prompt_confirmation(
                &format!("DANGER: {action}"),
                blast_radius,
                &format!("Type '{expected}' to confirm: "),
            )?;
            if reply == *expected {
                Ok(())
            } else {
                Err(CliError::GuardRefused(format!(
                    "confirmation mismatch; cancelled '{action}'"
                )))
            }
        }
    }
}

pub fn project_fields(value: &Value, fields: &[String]) -> Value {
    match value {
        Value::Array(items) => {
            Value::Array(items.iter().map(|it| project_object(it, fields)).collect())
        }
        other => project_object(other, fields),
    }
}

fn project_object(value: &Value, fields: &[String]) -> Value {
    let mut root = Map::new();
    for path in fields {
        let parts: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
        if !parts.is_empty() {
            if let Some(found) = lookup_path(value, &parts) {
                insert_path(&mut root, &parts, found.clone());
            }
        }
    }
    Value::Object(root)
}

fn lookup_path<'a>(mut cur: &'a Value, parts: &[&str]) -> Option<&'a Value> {
    for part in parts {
        cur = match cur {
            Value::Object(map) => map.get(*part)?,
            Value::Array(arr) => arr.get(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

fn insert_path(target: &mut Map<String, Value>, parts: &[&str], leaf: Value) {
    if parts.len() == 1 {
        target.insert(parts[0].to_string(), leaf);
        return;
    }
    let entry = target
        .entry(parts[0].to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    if let Some(map) = entry.as_object_mut() {
        insert_path(map, &parts[1..], leaf);
    }
}

pub fn format_plain(value: &Value) -> String {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Object(map) => map
                    .values()
                    .map(plain_scalar)
                    .collect::<Vec<_>>()
                    .join("\t"),
                other => plain_scalar(other),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(map) => {
            let mut lines = Vec::new();
            flatten_kv("", map, &mut lines);
            lines.join("\n")
        }
        other => plain_scalar(other),
    }
}

fn flatten_kv(prefix: &str, map: &Map<String, Value>, out: &mut Vec<String>) {
    for (k, v) in map {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            Value::Object(inner) => flatten_kv(&key, inner, out),
            other => out.push(format!("{key}={}", plain_scalar(other))),
        }
    }
}

fn plain_scalar(v: &Value) -> String {
    match v {
        Value::Null => "-".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.replace(['\t', '\n', '\r'], " "),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

pub fn render_table(headers: &[&str], rows: &[Vec<String>], no_color: bool) -> String {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (w, cell) in widths.iter_mut().zip(row.iter()) {
            *w = (*w).max(cell.chars().count());
        }
    }
    let fmt_row = |cells: &[String]| {
        cells
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{:<width$}", c, width = widths.get(i).copied().unwrap_or(0)))
            .collect::<Vec<_>>()
            .join("  ")
    };
    let header_cells: Vec<String> = headers.iter().map(|s| (*s).to_string()).collect();
    let header_line = fmt_row(&header_cells);
    let mut lines = Vec::with_capacity(rows.len() + 2);
    lines.push(if no_color {
        header_line
    } else {
        format!("\x1b[1m{header_line}\x1b[0m")
    });
    lines.push(
        widths
            .iter()
            .map(|w| "-".repeat(*w))
            .collect::<Vec<_>>()
            .join("  "),
    );
    lines.extend(rows.iter().map(|r| fmt_row(r)));
    lines.join("\n")
}

pub fn render_kv_card(title: &str, pairs: &[(&str, String)], no_color: bool) -> String {
    let max_k = pairs.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
    let mut lines = Vec::with_capacity(pairs.len() + 1);
    lines.push(if no_color {
        title.to_string()
    } else {
        format!("\x1b[1;36m{title}\x1b[0m")
    });
    for (k, v) in pairs {
        lines.push(format!("  {:<width$}  {v}", k, width = max_k));
    }
    lines.join("\n")
}

pub fn render_qr_utf8(payload: &str) -> CliResult<String> {
    let code = QrCode::new(payload.as_bytes())
        .map_err(|e| CliError::Server(format!("QR code generation failed: {e}")))?;
    let w = code.width();
    let colors = code.to_colors();
    let is_dark = |x: isize, y: isize| {
        x >= 0
            && y >= 0
            && (x as usize) < w
            && (y as usize) < w
            && matches!(colors[(y as usize) * w + (x as usize)], qrcode::Color::Dark)
    };
    let mut lines = Vec::new();
    let mut y = -1isize;
    while y <= w as isize {
        let line: String = (-1..=(w as isize))
            .map(|x| match (is_dark(x, y), is_dark(x, y + 1)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            })
            .collect();
        lines.push(line);
        y += 2;
    }
    Ok(lines.join("\n"))
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m {}s", secs % 60)
    }
}
