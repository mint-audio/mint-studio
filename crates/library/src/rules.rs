//! Rule trees (`library-rule`) compiled to SQL over `tracks t` (docs/library.md, Queries and rules).

use crate::error::{err, ErrorCode, Result};
use crate::tx::Tx;
use crate::types::*;
use crate::util::{camelot_code, check_key, compatible_codes, fold, is_plugin_id, local_midnight_ms, now_ms};
use rusqlite::types::Value;
use rusqlite::OptionalExtension;

/// An SQL fragment with its `?` parameters in order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sql {
    pub text: String,
    pub params: Vec<Value>,
}

impl Sql {
    pub fn new(text: impl Into<String>) -> Sql {
        Sql { text: text.into(), params: Vec::new() }
    }

    pub fn with(text: impl Into<String>, params: Vec<Value>) -> Sql {
        Sql { text: text.into(), params }
    }

    pub fn push(&mut self, text: &str) {
        self.text.push_str(text);
    }

    pub fn append(&mut self, other: Sql) {
        self.text.push_str(&other.text);
        self.params.extend(other.params);
    }

    fn join(parts: Vec<Sql>, sep: &str) -> Sql {
        let mut out = Sql::new("(");
        for (i, p) in parts.into_iter().enumerate() {
            if i > 0 {
                out.push(sep);
            }
            out.append(p);
        }
        out.push(")");
        out
    }
}

const MAX_DEPTH: usize = 4;

fn bad<T>(message: impl Into<String>) -> Result<T> {
    err(ErrorCode::InvalidRule, message)
}

/// How unknown tag and crate uids are treated: refused when a rule is written or a query is
/// run, matched as nothing when a stored smart crate is read after the tag or crate went away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Strictness {
    Strict,
    Lenient,
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(", ")
}

fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

fn text_columns(field: TextField) -> &'static [&'static str] {
    match field {
        TextField::Title => &["t.f_title"],
        TextField::Artist => &["t.f_artist"],
        TextField::Album => &["t.f_album"],
        TextField::Genre => &["t.f_genre"],
        TextField::Label => &["t.f_label"],
        TextField::Comment => &["t.f_comment"],
        TextField::FileName => &["t.f_file"],
        TextField::AnyText => &["t.f_title", "t.f_artist", "t.f_album", "t.f_genre", "t.f_label", "t.f_comment", "t.f_file"],
    }
}

fn number_column(field: NumberField) -> &'static str {
    match field {
        NumberField::Bpm => "t.eff_bpm",
        NumberField::Energy => "t.energy",
        NumberField::LoudnessLufs => "t.loudness_lufs",
        NumberField::DurationS => "(t.duration_ms / 1000.0)",
        NumberField::Year => "t.eff_year",
        NumberField::Rating => "t.rating",
        NumberField::PlayCount => "t.total_plays",
    }
}

fn finite(v: f64) -> Result<f64> {
    if v.is_finite() {
        Ok(v)
    } else {
        bad("rule numbers must be finite")
    }
}

/// Crates (kind `crate`) named by a crate rule: the crate itself, or every crate below a folder.
pub(crate) fn crates_below(tx: &Tx, uid: &str) -> Result<Vec<String>> {
    let mut stmt = tx.conn().prepare_cached(
        "WITH RECURSIVE below(uid, kind) AS (SELECT uid, kind FROM crate_nodes WHERE uid = ?1
           UNION ALL SELECT n.uid, n.kind FROM crate_nodes n JOIN below b ON n.parent = b.uid)
         SELECT uid FROM below WHERE kind = 'crate'",
    )?;
    let crates = stmt.query_map([uid], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(crates)
}

pub(crate) fn compile(tx: &Tx, group: &RuleGroup, strictness: Strictness) -> Result<Sql> {
    compile_group(tx, group, 1, strictness)
}

fn compile_group(tx: &Tx, group: &RuleGroup, depth: usize, strictness: Strictness) -> Result<Sql> {
    if depth > MAX_DEPTH {
        return bad(format!("rule groups nest at most {MAX_DEPTH} deep"));
    }
    if group.rules.is_empty() || group.rules.len() > 64 {
        return bad("a rule group has 1-64 rules");
    }
    let parts = group
        .rules
        .iter()
        .map(|item| match item {
            RuleItem::Group(g) => compile_group(tx, g, depth + 1, strictness),
            RuleItem::Rule(r) => compile_rule(tx, r, strictness),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Sql::join(parts, if group.match_ == Match::All { " AND " } else { " OR " }))
}

fn compile_rule(tx: &Tx, rule: &Rule, strictness: Strictness) -> Result<Sql> {
    Ok(match rule {
        Rule::Text { field, op, value } => {
            let n = value.chars().count();
            if n == 0 || n > 256 {
                return bad("text rule values are 1-256 characters");
            }
            let v = fold(value);
            let (pattern, cmp) = match op {
                TextOp::Contains | TextOp::NotContains => (format!("%{}%", like_escape(&v)), "LIKE ? ESCAPE '\\'"),
                TextOp::StartsWith => (format!("{}%", like_escape(&v)), "LIKE ? ESCAPE '\\'"),
                TextOp::Is | TextOp::IsNot => (v, "= ?"),
            };
            let parts =
                text_columns(*field).iter().map(|c| Sql::with(format!("coalesce({c}, '') {cmp}"), vec![Value::Text(pattern.clone())])).collect::<Vec<_>>();
            let any = Sql::join(parts, " OR ");
            match op {
                TextOp::NotContains | TextOp::IsNot => {
                    let mut s = Sql::new("NOT ");
                    s.append(any);
                    s
                }
                _ => any,
            }
        }
        Rule::Empty { field, op } => {
            let empty = match field {
                EmptyField::Title => "t.f_title IS NULL",
                EmptyField::Artist => "t.f_artist IS NULL",
                EmptyField::Album => "t.f_album IS NULL",
                EmptyField::Genre => "t.f_genre IS NULL",
                EmptyField::Label => "t.f_label IS NULL",
                EmptyField::Comment => "t.comment = ''",
                EmptyField::Year => "t.eff_year IS NULL",
                EmptyField::Bpm => "t.eff_bpm IS NULL",
                EmptyField::Key => "t.eff_key IS NULL",
                EmptyField::Energy => "t.energy IS NULL",
                EmptyField::Colour => "t.colour IS NULL",
            };
            match op {
                EmptyOp::IsEmpty => Sql::new(format!("({empty})")),
                EmptyOp::IsNotEmpty => Sql::new(format!("(NOT ({empty}))")),
            }
        }
        Rule::Number { field, op, value } => {
            let c = number_column(*field);
            let o = match op {
                NumberOp::Eq => "=",
                NumberOp::Ne => "<>",
                NumberOp::Lt => "<",
                NumberOp::Lte => "<=",
                NumberOp::Gt => ">",
                NumberOp::Gte => ">=",
            };
            Sql::with(format!("({c} IS NOT NULL AND {c} {o} ?)"), vec![Value::Real(finite(*value)?)])
        }
        Rule::Range { field, value: [low, high], .. } => {
            if finite(*low)? > finite(*high)? {
                return bad("between needs low <= high");
            }
            let c = number_column(*field);
            Sql::with(format!("({c} BETWEEN ? AND ?)"), vec![Value::Real(*low), Value::Real(*high)])
        }
        Rule::BpmNear { value, .. } => {
            if !(20.0..=400.0).contains(&value.bpm) || !(value.pct > 0.0 && value.pct <= 20.0) {
                return bad("near needs bpm 20-400 and pct in (0, 20]");
            }
            let mut centres = vec![value.bpm];
            if value.half_double {
                centres.extend([value.bpm / 2.0, value.bpm * 2.0]);
            }
            let parts = centres
                .into_iter()
                .map(|c| Sql::with("t.eff_bpm BETWEEN ? AND ?", vec![Value::Real(c * (1.0 - value.pct / 100.0)), Value::Real(c * (1.0 + value.pct / 100.0))]))
                .collect();
            Sql::join(parts, " OR ")
        }
        Rule::Key { op, value, .. } => {
            check_key(value).or_else(|e| bad(e.message))?;
            match op {
                KeyOp::Is => Sql::with("(t.eff_key = ?)", vec![Value::Integer(camelot_code(*value))]),
                KeyOp::IsNot => Sql::with("(t.eff_key IS NOT NULL AND t.eff_key <> ?)", vec![Value::Integer(camelot_code(*value))]),
                KeyOp::CompatibleWith => {
                    let codes = compatible_codes(*value);
                    Sql::with(format!("(t.eff_key IN ({}))", placeholders(codes.len())), codes.iter().map(|c| Value::Integer(*c)).collect())
                }
            }
        }
        Rule::Tag { op, value, .. } => {
            if value.is_empty() || value.len() > 64 {
                return bad("tag rules name 1-64 tags");
            }
            let mut known = Vec::new();
            for tag in value {
                let exists: Option<String> = tx.conn().prepare_cached("SELECT uid FROM tags WHERE uid = ?1")?.query_row([tag], |r| r.get(0)).optional()?;
                match (exists, strictness) {
                    (Some(_), _) => known.push(tag.clone()),
                    (None, Strictness::Strict) => return bad(format!("unknown tag {tag}")),
                    (None, Strictness::Lenient) => {}
                }
            }
            if known.is_empty() {
                return Ok(Sql::new(if *op == TagOp::HasNone { "1" } else { "0" }));
            }
            let list = placeholders(known.len());
            let params: Vec<Value> = known.iter().cloned().map(Value::Text).collect();
            match op {
                TagOp::HasAny => Sql::with(format!("EXISTS (SELECT 1 FROM track_tags tt WHERE tt.track = t.uid AND tt.tag IN ({list}))"), params),
                TagOp::HasNone => Sql::with(format!("NOT EXISTS (SELECT 1 FROM track_tags tt WHERE tt.track = t.uid AND tt.tag IN ({list}))"), params),
                TagOp::HasAll if known.len() < value.len() => Sql::new("0"),
                TagOp::HasAll => {
                    let mut p = params;
                    p.push(Value::Integer(known.len() as i64));
                    Sql::with(format!("((SELECT count(*) FROM track_tags tt WHERE tt.track = t.uid AND tt.tag IN ({list})) = ?)"), p)
                }
            }
        }
        Rule::Colour { op, value, .. } => {
            if value.is_empty() {
                return bad("colour rules name at least one colour");
            }
            let list = placeholders(value.len());
            let params = value.iter().map(|c| Value::Integer(c.index())).collect();
            match op {
                SetOp::In => Sql::with(format!("(t.colour IN ({list}))"), params),
                SetOp::NotIn => Sql::with(format!("(t.colour IS NULL OR t.colour NOT IN ({list}))"), params),
            }
        }
        Rule::DateInLast { field, op, value } => {
            if !(1..=36500).contains(value) {
                return bad("in_last_days takes 1-36500 days");
            }
            let cutoff = Value::Integer(now_ms() - i64::from(*value) * 86_400_000);
            match (field, op) {
                (DateField::DateAdded, DaysOp::InLastDays) => Sql::with("(t.added_at >= ?)", vec![cutoff]),
                (DateField::DateAdded, DaysOp::NotInLastDays) => Sql::with("(t.added_at < ?)", vec![cutoff]),
                (DateField::LastPlayed, DaysOp::InLastDays) => Sql::with("(t.last_played_at >= ?)", vec![cutoff]),
                // Never played counts as not played recently.
                (DateField::LastPlayed, DaysOp::NotInLastDays) => Sql::with("(t.last_played_at IS NULL OR t.last_played_at < ?)", vec![cutoff]),
            }
        }
        Rule::Date { field, op, value } => {
            let midnight = Value::Integer(local_midnight_ms(value)?);
            let c = match field {
                DateField::DateAdded => "t.added_at",
                DateField::LastPlayed => "t.last_played_at",
            };
            match op {
                DateOp::Before => Sql::with(format!("({c} < ?)"), vec![midnight]),
                DateOp::After => Sql::with(format!("({c} >= ?)"), vec![midnight]),
            }
        }
        Rule::Bool { field, value, .. } => {
            let c = match field {
                BoolField::HasStems => "t.has_stems",
                BoolField::HasCues => "t.has_cues",
                BoolField::HasEdits => "t.has_edits",
                BoolField::Analyzed => "(t.analyzed_at IS NOT NULL)",
                BoolField::Missing => "t.missing",
                BoolField::GridLocked => "t.grid_locked",
            };
            Sql::with(format!("({c} = ?)"), vec![Value::Integer(i64::from(*value))])
        }
        Rule::Source { op, value, .. } => {
            if !is_plugin_id(value) {
                return bad(format!("{value:?} is not a plugin id"));
            }
            let exists = "EXISTS (SELECT 1 FROM track_locations l WHERE l.track = t.uid AND l.plugin_id = ?)";
            match op {
                SourceOp::Is => Sql::with(exists, vec![Value::Text(value.clone())]),
                SourceOp::IsNot => Sql::with(format!("NOT {exists}"), vec![Value::Text(value.clone())]),
            }
        }
        Rule::Crate { op, value, .. } => {
            let kind: Option<String> = tx.conn().prepare_cached("SELECT kind FROM crate_nodes WHERE uid = ?1")?.query_row([value], |r| r.get(0)).optional()?;
            let crates = match (kind.as_deref(), strictness) {
                (Some("smart"), Strictness::Strict) => return bad("a crate rule cannot name a smart crate"),
                (None, Strictness::Strict) => return bad(format!("unknown crate {value}")),
                (Some("smart"), Strictness::Lenient) | (None, Strictness::Lenient) => Vec::new(),
                (Some(_), _) => crates_below(tx, value)?,
            };
            if crates.is_empty() {
                return Ok(Sql::new(if *op == SetOp::NotIn { "1" } else { "0" }));
            }
            let exists = format!("EXISTS (SELECT 1 FROM crate_entries ce WHERE ce.track = t.uid AND ce.crate IN ({}))", placeholders(crates.len()));
            let params = crates.into_iter().map(Value::Text).collect();
            match op {
                SetOp::In => Sql::with(exists, params),
                SetOp::NotIn => Sql::with(format!("NOT {exists}"), params),
            }
        }
    })
}
