use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::BufRead;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::Subscriber;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;

const _: Option<&str> = option_env!("TASKLEDGER_STAGE_SRC");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedSpan {
    pub name: String,
    pub parent_name: Option<String>,
    pub fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct SpanFieldStorage {
    parent_name: Option<String>,
    fields: BTreeMap<String, String>,
}

struct FieldMapVisitor<'a>(&'a mut BTreeMap<String, String>);

impl Visit for FieldMapVisitor<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
}

#[derive(Clone, Default)]
pub struct SpanRecorder {
    completed: Arc<Mutex<Vec<RecordedSpan>>>,
}

impl SpanRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> Vec<RecordedSpan> {
        let guard = self
            .completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clone()
    }
}

impl<S> Layer<S> for SpanRecorder
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if let Some(span_ref) = ctx.span(id) {
            let parent_name = span_ref.parent().map(|p| p.name().to_string());
            let mut storage = SpanFieldStorage {
                parent_name,
                fields: BTreeMap::new(),
            };
            attrs.record(&mut FieldMapVisitor(&mut storage.fields));
            span_ref.extensions_mut().insert(storage);
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        if let Some(span_ref) = ctx.span(id)
            && let Some(storage) = span_ref.extensions_mut().get_mut::<SpanFieldStorage>()
        {
            values.record(&mut FieldMapVisitor(&mut storage.fields));
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        if let Some(span_ref) = ctx.span(&id) {
            let name = span_ref.name().to_string();
            let (parent_name, fields) = span_ref
                .extensions_mut()
                .remove::<SpanFieldStorage>()
                .map_or_else(|| (None, BTreeMap::new()), |s| (s.parent_name, s.fields));
            let mut guard = self
                .completed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.push(RecordedSpan {
                name,
                parent_name,
                fields,
            });
        }
    }
}

pub fn with_span_recorder<T, F>(f: F) -> (T, Vec<RecordedSpan>)
where
    F: FnOnce() -> T,
{
    let recorder = SpanRecorder::new();
    let subscriber = tracing_subscriber::registry().with(recorder.clone());
    let output = tracing::subscriber::with_default(subscriber, f);
    (output, recorder.snapshot())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditSummary {
    pub applied: usize,
    pub duplicates: usize,
    pub stale_fences: usize,
    pub total_credits: i64,
    pub scheduled_order: Vec<String>,
    pub deferred_order: Vec<String>,
}

#[derive(Debug, Error)]
pub enum AuditError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("malformed json on line {line}: {message}")]
    MalformedJson { line: usize, message: String },
    #[error("blank required field: {0}")]
    BlankField(&'static str),
    #[error("blank tag")]
    BlankTag,
    #[error("unsupported float in canonical payload")]
    UnsupportedPayloadFloat,
    #[error("idempotency conflict for key: {0}")]
    IdempotencyConflict(String),
    #[error("invalid scheduler limits")]
    InvalidLimits,
}

impl AuditError {
    pub fn oracle_error_string(&self) -> String {
        match self {
            Self::BlankField(field) => format!("BlankField:{field}"),
            Self::BlankTag => "BlankTag".to_string(),
            Self::IdempotencyConflict(key) => format!("IdempotencyConflict:{key}"),
            Self::InvalidLimits => "InvalidLimits".to_string(),
            Self::UnsupportedPayloadFloat => "UnsupportedType:float".to_string(),
            Self::MalformedJson { line, .. } => format!("MalformedJson:{line}"),
            Self::Io(err) => format!("Io:{err}"),
        }
    }
}

#[derive(Default)]
enum CanonValue<'a> {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float,
    Str(Cow<'a, str>),
    Array(Vec<CanonValue<'a>>),
    Object(Vec<(Cow<'a, str>, CanonValue<'a>)>),
}

#[inline]
fn skip_ws(b: &[u8], pos: &mut usize) {
    let mut p = *pos;
    while p < b.len() {
        match b[p] {
            b' ' | b'\t' | b'\r' | b'\n' => p += 1,
            _ => break,
        }
    }
    *pos = p;
}

fn parse_json_str<'a>(line: &'a str, pos: &mut usize) -> Result<Cow<'a, str>, &'static str> {
    let b = line.as_bytes();
    skip_ws(b, pos);
    if *pos >= b.len() || b[*pos] != b'"' {
        return Err("expected string quote");
    }
    let quote_start = *pos;
    *pos += 1;
    let content_start = *pos;
    let mut p = *pos;
    let mut has_escape = false;

    while p < b.len() {
        let ch = b[p];
        if ch == b'"' {
            *pos = p + 1;
            if !has_escape {
                return Ok(Cow::Borrowed(&line[content_start..p]));
            }
            let decoded: String = serde_json::from_str(&line[quote_start..=p])
                .map_err(|_| "invalid string escape")?;
            return Ok(Cow::Owned(decoded));
        }
        if ch == b'\\' {
            has_escape = true;
            p += 2;
            continue;
        }
        if ch < 0x20 {
            return Err("unescaped control character in string");
        }
        p += 1;
    }
    Err("unterminated string literal")
}

fn parse_json_i64(line: &str, pos: &mut usize) -> Result<i64, &'static str> {
    let b = line.as_bytes();
    skip_ws(b, pos);
    let mut p = *pos;
    if p >= b.len() {
        return Err("expected integer");
    }
    let neg = if b[p] == b'-' {
        p += 1;
        true
    } else {
        false
    };
    if p >= b.len() || !b[p].is_ascii_digit() {
        return Err("expected digit");
    }
    if b[p] == b'0' && p + 1 < b.len() && b[p + 1].is_ascii_digit() {
        return Err("leading zero forbidden");
    }
    let mut acc: u64 = 0;
    while p < b.len() && b[p].is_ascii_digit() {
        acc = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add(u64::from(b[p] - b'0')))
            .ok_or("integer overflow")?;
        p += 1;
    }
    if p < b.len() && matches!(b[p], b'.' | b'e' | b'E') {
        return Err("expected integer, got float");
    }
    *pos = p;
    if neg {
        if acc == (i64::MAX as u64) + 1 {
            Ok(i64::MIN)
        } else {
            i64::try_from(acc).map(|v| -v).map_err(|_| "i64 underflow")
        }
    } else {
        i64::try_from(acc).map_err(|_| "i64 overflow")
    }
}

fn parse_canon_value<'a>(line: &'a str, pos: &mut usize) -> Result<CanonValue<'a>, &'static str> {
    let b = line.as_bytes();
    skip_ws(b, pos);
    if *pos >= b.len() {
        return Err("unexpected eof");
    }
    match b[*pos] {
        b'"' => parse_json_str(line, pos).map(CanonValue::Str),
        b'n' => {
            if b[*pos..].starts_with(b"null") {
                *pos += 4;
                Ok(CanonValue::Null)
            } else {
                Err("invalid literal")
            }
        }
        b't' => {
            if b[*pos..].starts_with(b"true") {
                *pos += 4;
                Ok(CanonValue::Bool(true))
            } else {
                Err("invalid literal")
            }
        }
        b'f' => {
            if b[*pos..].starts_with(b"false") {
                *pos += 5;
                Ok(CanonValue::Bool(false))
            } else {
                Err("invalid literal")
            }
        }
        b'[' => {
            *pos += 1;
            skip_ws(b, pos);
            let mut items = Vec::new();
            if *pos < b.len() && b[*pos] == b']' {
                *pos += 1;
                return Ok(CanonValue::Array(items));
            }
            loop {
                items.push(parse_canon_value(line, pos)?);
                skip_ws(b, pos);
                if *pos >= b.len() {
                    return Err("unclosed array");
                }
                match b[*pos] {
                    b',' => *pos += 1,
                    b']' => {
                        *pos += 1;
                        return Ok(CanonValue::Array(items));
                    }
                    _ => return Err("expected ',' or ']'"),
                }
            }
        }
        b'{' => {
            *pos += 1;
            skip_ws(b, pos);
            let mut entries: Vec<(Cow<'a, str>, CanonValue<'a>)> = Vec::new();
            if *pos < b.len() && b[*pos] == b'}' {
                *pos += 1;
                return Ok(CanonValue::Object(entries));
            }
            loop {
                let key = parse_json_str(line, pos)?;
                skip_ws(b, pos);
                if *pos >= b.len() || b[*pos] != b':' {
                    return Err("expected ':'");
                }
                *pos += 1;
                let val = parse_canon_value(line, pos)?;
                entries.push((key, val));
                skip_ws(b, pos);
                if *pos >= b.len() {
                    return Err("unclosed object");
                }
                match b[*pos] {
                    b',' => *pos += 1,
                    b'}' => {
                        *pos += 1;
                        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
                        if entries.windows(2).any(|w| w[0].0 == w[1].0) {
                            let mut deduped: Vec<(Cow<'a, str>, CanonValue<'a>)> =
                                Vec::with_capacity(entries.len());
                            for (k, v) in entries {
                                if let Some(last) = deduped.last_mut()
                                    && last.0 == k
                                {
                                    last.1 = v;
                                    continue;
                                }
                                deduped.push((k, v));
                            }
                            return Ok(CanonValue::Object(deduped));
                        }
                        return Ok(CanonValue::Object(entries));
                    }
                    _ => return Err("expected ',' or '}'"),
                }
            }
        }
        b'-' | b'0'..=b'9' => {
            let start = *pos;
            let mut p = start;
            if b[p] == b'-' {
                p += 1;
            }
            if p >= b.len() || !b[p].is_ascii_digit() {
                return Err("invalid number");
            }
            if b[p] == b'0' && p + 1 < b.len() && b[p + 1].is_ascii_digit() {
                return Err("leading zero");
            }
            while p < b.len() && b[p].is_ascii_digit() {
                p += 1;
            }
            let mut is_float = false;
            if p < b.len() && b[p] == b'.' {
                is_float = true;
                p += 1;
                if p >= b.len() || !b[p].is_ascii_digit() {
                    return Err("invalid fraction");
                }
                while p < b.len() && b[p].is_ascii_digit() {
                    p += 1;
                }
            }
            if p < b.len() && matches!(b[p], b'e' | b'E') {
                is_float = true;
                p += 1;
                if p < b.len() && matches!(b[p], b'+' | b'-') {
                    p += 1;
                }
                if p >= b.len() || !b[p].is_ascii_digit() {
                    return Err("invalid exponent");
                }
                while p < b.len() && b[p].is_ascii_digit() {
                    p += 1;
                }
            }
            *pos = p;
            let token = &line[start..p];
            if is_float {
                return Ok(CanonValue::Float);
            }
            if let Ok(i) = token.parse::<i64>() {
                Ok(CanonValue::Int(i))
            } else if let Ok(u) = token.parse::<u64>() {
                Ok(CanonValue::Uint(u))
            } else {
                Err("number out of 64-bit range")
            }
        }
        _ => Err("unexpected token"),
    }
}

struct ParsedLineCommand<'a> {
    idempotency_key: Cow<'a, str>,
    task_id: Cow<'a, str>,
    tenant: Cow<'a, str>,
    tool_name: Cow<'a, str>,
    tags: Vec<Cow<'a, str>>,
    payload: CanonValue<'a>,
    fencing_token: i64,
    credits: i64,
    priority: i64,
}

fn parse_command_line<'a>(
    line: &'a str,
    line_no: usize,
) -> Result<ParsedLineCommand<'a>, AuditError> {
    let err_at = |msg: &str| AuditError::MalformedJson {
        line: line_no,
        message: msg.to_string(),
    };
    let b = line.as_bytes();
    let mut pos = 0usize;
    skip_ws(b, &mut pos);
    if pos >= b.len() || b[pos] != b'{' {
        return Err(err_at("expected JSON object"));
    }
    pos += 1;
    skip_ws(b, &mut pos);

    let mut idempotency_key: Option<Cow<'a, str>> = None;
    let mut task_id: Option<Cow<'a, str>> = None;
    let mut tenant: Option<Cow<'a, str>> = None;
    let mut tool_name: Option<Cow<'a, str>> = None;
    let mut tags: Vec<Cow<'a, str>> = Vec::new();
    let mut payload = CanonValue::Object(Vec::new());
    let mut fencing_token: Option<i64> = None;
    let mut credits: Option<i64> = None;
    let mut priority: Option<i64> = None;

    if pos < b.len() && b[pos] == b'}' {
        return Err(err_at("missing required fields"));
    }

    loop {
        let key = parse_json_str(line, &mut pos).map_err(err_at)?;
        skip_ws(b, &mut pos);
        if pos >= b.len() || b[pos] != b':' {
            return Err(err_at("expected ':'"));
        }
        pos += 1;

        match key.as_ref() {
            "idempotency_key" => {
                idempotency_key = Some(parse_json_str(line, &mut pos).map_err(err_at)?)
            }
            "task_id" => task_id = Some(parse_json_str(line, &mut pos).map_err(err_at)?),
            "tenant" => tenant = Some(parse_json_str(line, &mut pos).map_err(err_at)?),
            "tool_name" => tool_name = Some(parse_json_str(line, &mut pos).map_err(err_at)?),
            "fencing_token" => {
                fencing_token = Some(parse_json_i64(line, &mut pos).map_err(err_at)?)
            }
            "credits" => credits = Some(parse_json_i64(line, &mut pos).map_err(err_at)?),
            "priority" => priority = Some(parse_json_i64(line, &mut pos).map_err(err_at)?),
            "tags" => {
                skip_ws(b, &mut pos);
                if pos >= b.len() || b[pos] != b'[' {
                    return Err(err_at("expected array for tags"));
                }
                pos += 1;
                skip_ws(b, &mut pos);
                tags.clear();
                if pos < b.len() && b[pos] == b']' {
                    pos += 1;
                } else {
                    loop {
                        tags.push(parse_json_str(line, &mut pos).map_err(err_at)?);
                        skip_ws(b, &mut pos);
                        if pos >= b.len() {
                            return Err(err_at("unclosed tags array"));
                        }
                        match b[pos] {
                            b',' => pos += 1,
                            b']' => {
                                pos += 1;
                                break;
                            }
                            _ => return Err(err_at("expected ',' or ']' in tags")),
                        }
                    }
                }
            }
            "payload" => payload = parse_canon_value(line, &mut pos).map_err(err_at)?,
            _ => {
                let _ignored = parse_canon_value(line, &mut pos).map_err(err_at)?;
            }
        }

        skip_ws(b, &mut pos);
        if pos >= b.len() {
            return Err(err_at("unclosed command object"));
        }
        match b[pos] {
            b',' => pos += 1,
            b'}' => {
                pos += 1;
                break;
            }
            _ => return Err(err_at("expected ',' or '}'")),
        }
    }

    skip_ws(b, &mut pos);
    if pos != b.len() {
        return Err(err_at("trailing characters after JSON object"));
    }

    Ok(ParsedLineCommand {
        idempotency_key: idempotency_key.ok_or_else(|| err_at("missing idempotency_key"))?,
        task_id: task_id.ok_or_else(|| err_at("missing task_id"))?,
        tenant: tenant.ok_or_else(|| err_at("missing tenant"))?,
        tool_name: tool_name.ok_or_else(|| err_at("missing tool_name"))?,
        tags,
        payload,
        fencing_token: fencing_token.ok_or_else(|| err_at("missing fencing_token"))?,
        credits: credits.ok_or_else(|| err_at("missing credits"))?,
        priority: priority.ok_or_else(|| err_at("missing priority"))?,
    })
}

#[inline]
fn fnv_feed(h: &mut u64, bytes: &[u8]) {
    let mut state = *h;
    for &b in bytes {
        state ^= u64::from(b);
        state = state.wrapping_mul(0x0100_0000_01b3);
    }
    *h = state;
}

fn fnv_u64_decimal(h: &mut u64, mut val: u64) {
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    if val == 0 {
        fnv_feed(h, b"0");
        return;
    }
    while val > 0 {
        pos -= 1;
        buf[pos] = b'0' + (val % 10) as u8;
        val /= 10;
    }
    fnv_feed(h, &buf[pos..]);
}

fn fnv_i64_decimal(h: &mut u64, val: i64) {
    if val < 0 {
        fnv_feed(h, b"-");
        fnv_u64_decimal(h, val.unsigned_abs());
    } else {
        fnv_u64_decimal(h, val as u64);
    }
}

fn fnv_json_str(h: &mut u64, s: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    fnv_feed(h, b"\"");
    let bytes = s.as_bytes();
    let mut start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        let esc: Option<&[u8]> = match b {
            b'"' => Some(b"\\\""),
            b'\\' => Some(b"\\\\"),
            0x08 => Some(b"\\b"),
            0x0c => Some(b"\\f"),
            b'\n' => Some(b"\\n"),
            b'\r' => Some(b"\\r"),
            b'\t' => Some(b"\\t"),
            0x00..=0x1f => None,
            _ => continue,
        };
        if start < i {
            fnv_feed(h, &bytes[start..i]);
        }
        if let Some(seq) = esc {
            fnv_feed(h, seq);
        } else {
            let u_esc = [
                b'\\',
                b'u',
                b'0',
                b'0',
                HEX[(b >> 4) as usize],
                HEX[(b & 0x0f) as usize],
            ];
            fnv_feed(h, &u_esc);
        }
        start = i + 1;
    }
    if start < bytes.len() {
        fnv_feed(h, &bytes[start..]);
    }
    fnv_feed(h, b"\"");
}

fn fnv_json_value(h: &mut u64, val: &CanonValue<'_>) -> Result<(), AuditError> {
    match val {
        CanonValue::Null => fnv_feed(h, b"null"),
        CanonValue::Bool(true) => fnv_feed(h, b"true"),
        CanonValue::Bool(false) => fnv_feed(h, b"false"),
        CanonValue::Int(i) => fnv_i64_decimal(h, *i),
        CanonValue::Uint(u) => fnv_u64_decimal(h, *u),
        CanonValue::Float => return Err(AuditError::UnsupportedPayloadFloat),
        CanonValue::Str(s) => fnv_json_str(h, s),
        CanonValue::Array(items) => {
            fnv_feed(h, b"[");
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    fnv_feed(h, b",");
                }
                fnv_json_value(h, item)?;
            }
            fnv_feed(h, b"]");
        }
        CanonValue::Object(entries) => {
            fnv_feed(h, b"{");
            for (idx, (k, v)) in entries.iter().enumerate() {
                if idx > 0 {
                    fnv_feed(h, b",");
                }
                fnv_json_str(h, k);
                fnv_feed(h, b":");
                fnv_json_value(h, v)?;
            }
            fnv_feed(h, b"}");
        }
    }
    Ok(())
}

fn hash_canonical_doc(
    payload: &CanonValue<'_>,
    tags: &[&str],
    task_id: &str,
    tenant: &str,
    tool_name: &str,
) -> Result<u64, AuditError> {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv_feed(&mut h, b"{\"payload\":");
    fnv_json_value(&mut h, payload)?;
    fnv_feed(&mut h, b",\"tags\":[");
    for (idx, tag) in tags.iter().enumerate() {
        if idx > 0 {
            fnv_feed(&mut h, b",");
        }
        fnv_json_str(&mut h, tag);
    }
    fnv_feed(&mut h, b"],\"task_id\":");
    fnv_json_str(&mut h, task_id);
    fnv_feed(&mut h, b",\"tenant\":");
    fnv_json_str(&mut h, tenant);
    fnv_feed(&mut h, b",\"tool_name\":");
    fnv_json_str(&mut h, tool_name);
    fnv_feed(&mut h, b"}");
    Ok(h)
}

struct StringInterner {
    slots: Vec<u32>,
    hashes: Vec<u64>,
    values: Vec<String>,
}

impl Default for StringInterner {
    fn default() -> Self {
        Self::with_capacity(256)
    }
}

impl StringInterner {
    fn with_capacity(cap: usize) -> Self {
        let table_len = (cap * 2).next_power_of_two().max(64);
        Self {
            slots: vec![u32::MAX; table_len],
            hashes: Vec::with_capacity(cap),
            values: Vec::with_capacity(cap),
        }
    }

    fn hash_str(s: &str) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        fnv_feed(&mut h, s.as_bytes());
        h
    }

    fn rehash(&mut self) {
        let new_len = self.slots.len() * 2;
        self.slots.clear();
        self.slots.resize(new_len, u32::MAX);
        let mask = new_len - 1;
        for (id, &h) in self.hashes.iter().enumerate() {
            let mut idx = (h as usize) & mask;
            while self.slots[idx] != u32::MAX {
                idx = (idx + 1) & mask;
            }
            self.slots[idx] = id as u32;
        }
    }

    fn intern(&mut self, s: &str) -> u32 {
        if (self.values.len() + 1) * 2 >= self.slots.len() {
            self.rehash();
        }
        let h = Self::hash_str(s);
        let mask = self.slots.len() - 1;
        let mut idx = (h as usize) & mask;
        loop {
            let slot = self.slots[idx];
            if slot == u32::MAX {
                let id = self.values.len() as u32;
                self.values.push(s.to_string());
                self.hashes.push(h);
                self.slots[idx] = id;
                return id;
            }
            if self.hashes[slot as usize] == h && self.values[slot as usize] == s {
                return slot;
            }
            idx = (idx + 1) & mask;
        }
    }

    fn resolve(&self, id: u32) -> &str {
        &self.values[id as usize]
    }

    fn len(&self) -> usize {
        self.values.len()
    }
}

struct CandidateTask {
    task_sym: u32,
    tenant_sym: u32,
    priority: i64,
    seq: usize,
    key_sym: u32,
}

pub fn stream_audit_summary<R: BufRead>(
    mut reader: R,
    max_per_tenant: usize,
    limit: usize,
) -> Result<AuditSummary, AuditError> {
    if max_per_tenant < 1 {
        return Err(AuditError::InvalidLimits);
    }

    let spans_enabled =
        tracing::dispatcher::get_default(|d| !d.is::<tracing::subscriber::NoSubscriber>());
    let stream_span = if spans_enabled {
        Some(tracing::info_span!(
            "audit_stream",
            max_per_tenant = max_per_tenant as u64,
            limit = limit as u64,
            applied = tracing::field::Empty,
            total_credits = tracing::field::Empty
        ))
    } else {
        None
    };
    let _stream_enter = stream_span.as_ref().map(tracing::Span::enter);

    let mut line_buf = String::with_capacity(512);
    let mut line_no = 0usize;
    let mut cmd_seq = 0usize;

    let mut task_interner = StringInterner::default();
    let mut tenant_interner = StringInterner::default();
    let mut key_interner = StringInterner::default();

    // Maps key_sym -> Some(fingerprint) once Applied; None if only seen as StaleFenceRejected so far.
    let mut key_states: Vec<Option<u64>> = Vec::new();
    let mut high_fence: Vec<i64> = Vec::new();
    let mut candidates: Vec<CandidateTask> = Vec::new();

    let mut applied = 0usize;
    let mut duplicates = 0usize;
    let mut stale_fences = 0usize;
    let mut total_credits = 0i64;

    loop {
        line_buf.clear();
        let bytes_read = reader.read_line(&mut line_buf)?;
        if bytes_read == 0 {
            break;
        }
        line_no += 1;

        let trimmed_line = line_buf.trim();
        if trimmed_line.is_empty() {
            continue;
        }

        let raw = parse_command_line(trimmed_line, line_no)?;

        let task_id = raw.task_id.trim();
        if task_id.is_empty() {
            return Err(AuditError::BlankField("task_id"));
        }
        let tenant = raw.tenant.trim();
        if tenant.is_empty() {
            return Err(AuditError::BlankField("tenant"));
        }
        let tool_name = raw.tool_name.trim();
        if tool_name.is_empty() {
            return Err(AuditError::BlankField("tool_name"));
        }

        let mut clean_tags: Vec<&str> = Vec::with_capacity(raw.tags.len());
        for t in &raw.tags {
            let ct = t.trim();
            if ct.is_empty() {
                return Err(AuditError::BlankTag);
            }
            clean_tags.push(ct);
        }
        clean_tags.sort_unstable();
        clean_tags.dedup();

        let fingerprint =
            hash_canonical_doc(&raw.payload, &clean_tags, task_id, tenant, tool_name)?;

        let task_sym = task_interner.intern(task_id);
        if high_fence.len() <= task_sym as usize {
            high_fence.resize(task_sym as usize + 1, 0);
        }
        let tenant_sym = tenant_interner.intern(tenant);
        let key_sym = key_interner.intern(raw.idempotency_key.as_ref());
        if key_states.len() <= key_sym as usize {
            key_states.resize(key_sym as usize + 1, None);
        }

        let cmd_span = if spans_enabled {
            Some(tracing::info_span!(
                "audit_command",
                tenant = %tenant,
                task_id = %task_id,
                outcome = tracing::field::Empty
            ))
        } else {
            None
        };
        let _cmd_enter = cmd_span.as_ref().map(tracing::Span::enter);

        if let Some(prev_fp) = key_states[key_sym as usize] {
            if prev_fp == fingerprint {
                duplicates += 1;
                if let Some(ref s) = cmd_span {
                    s.record("outcome", "DuplicateIgnored");
                }
            } else {
                if let Some(ref s) = cmd_span {
                    s.record("outcome", "IdempotencyConflict");
                }
                return Err(AuditError::IdempotencyConflict(
                    raw.idempotency_key.into_owned(),
                ));
            }
        } else {
            let cur_fence = high_fence[task_sym as usize];
            if raw.fencing_token <= cur_fence {
                stale_fences += 1;
                if let Some(ref s) = cmd_span {
                    s.record("outcome", "StaleFenceRejected");
                }
            } else {
                key_states[key_sym as usize] = Some(fingerprint);
                high_fence[task_sym as usize] = raw.fencing_token;
                total_credits += raw.credits;
                applied += 1;
                if let Some(ref s) = cmd_span {
                    s.record("outcome", "Applied");
                }
            }
        }

        candidates.push(CandidateTask {
            task_sym,
            tenant_sym,
            priority: raw.priority,
            seq: cmd_seq,
            key_sym,
        });
        cmd_seq += 1;
    }

    let mut sched_tasks: Vec<CandidateTask> = candidates
        .into_iter()
        .filter(|t| key_states[t.key_sym as usize].is_some())
        .collect();

    sched_tasks.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.seq.cmp(&b.seq))
            .then_with(|| {
                task_interner
                    .resolve(a.task_sym)
                    .cmp(task_interner.resolve(b.task_sym))
            })
    });

    let mut tenant_counts: Vec<usize> = vec![0; tenant_interner.len()];
    let mut scheduled_order = Vec::with_capacity(sched_tasks.len().min(limit));
    let mut deferred_order = Vec::new();

    for item in sched_tasks {
        let used = tenant_counts[item.tenant_sym as usize];
        let tid = task_interner.resolve(item.task_sym).to_string();
        if scheduled_order.len() < limit && used < max_per_tenant {
            tenant_counts[item.tenant_sym as usize] = used + 1;
            scheduled_order.push(tid);
        } else {
            deferred_order.push(tid);
        }
    }

    if let Some(ref s) = stream_span {
        s.record("applied", applied as u64);
        s.record("total_credits", total_credits);
    }

    Ok(AuditSummary {
        applied,
        duplicates,
        stale_fences,
        total_credits,
        scheduled_order,
        deferred_order,
    })
}
