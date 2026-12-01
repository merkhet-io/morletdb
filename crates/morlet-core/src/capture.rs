//! Triggered-capture setups (#688, docs/triggered-captures.md): validation and RFC 8785 canonical JSON.
//!
//! A setup is everything that makes two captures comparable sample for sample. Its fingerprint is the SHA-256 of
//! its canonical JSON ([RFC 8785](https://www.rfc-editor.org/rfc/rfc8785)), so the server, the embedded edition and
//! the SDK compute the same value. RFC 8785 serializes numbers as IEEE-754 doubles, which can round a decimal, so a
//! setup holds no non-integer numbers: it is restricted to objects, arrays, strings and integers of magnitude below
//! 2^53, and quantities that are not integers are strings in normalized decimal form. For that restricted shape the
//! canonical form is: object members sorted by the UTF-16 code units of their names, no whitespace, strings escaped
//! as ECMAScript `JSON.stringify` does (`\"`, `\\`, `\b`, `\t`, `\n`, `\f`, `\r`, other controls as `\u00xx` in
//! lowercase hex, everything else literal UTF-8), integers in plain decimal. This module has no dependencies: the
//! caller computes SHA-256 of [`canonical`]'s bytes (the server uses PostgreSQL's `sha256`).

use std::cmp::Ordering;
use std::fmt::Write;

/// The largest integer magnitude a setup may hold, exclusive: 2^53, where IEEE-754 doubles stop being exact.
pub const INTEGER_LIMIT: i64 = 1 << 53;
/// The most samples a role's buffer may hold: the limit of the server's whole-interval indicators
/// (`morlet_interval_indicators`), so every stored capture can be compared; one raw read also verifies a retry.
pub const MAX_BUFFER_SAMPLES: i64 = 4_194_304;
/// Deepest nesting accepted.
pub const MAX_DEPTH: usize = 32;

/// A setup value: the restricted JSON shape. Objects keep their members in input order; [`canonical`] sorts them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Object(Vec<(String, Value)>),
    Array(Vec<Value>),
    String(String),
    Integer(i64),
}

/// One role of a validated setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Role {
    pub name: String,
    /// Normalized decimal string, as written in the setup.
    pub rate_hz: String,
    pub buffer_samples: i64,
    pub pretrigger_samples: i64,
}

/// Whether `s` is a decimal in normalized form: an optional minus sign, digits without leading zeros, and an
/// optional fraction without trailing zeros; no exponent, no trailing point, and no negative zero
/// (`"25600"`, `"0.001"`, `"-1.5"`; not `"025"`, `"1.0"`, `"1."`, `".5"`, `"1e3"`, `"-0"`, `"+1"`).
pub fn is_normalized_decimal(s: &str) -> bool {
    let unsigned = s.strip_prefix('-').unwrap_or(s);
    let (int, frac) = match unsigned.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (unsigned, None),
    };
    let int_ok = !int.is_empty()
        && int.bytes().all(|b| b.is_ascii_digit())
        && (int == "0" || !int.starts_with('0'));
    let frac_ok = match frac {
        None => true,
        Some(f) => !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()) && !f.ends_with('0'),
    };
    let zero = int == "0" && frac.is_none();
    int_ok && frac_ok && !(zero && s.starts_with('-'))
}

fn check_types(v: &Value, path: &str, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!(
            "setup nests deeper than {MAX_DEPTH} levels at {path}"
        ));
    }
    match v {
        Value::Object(members) => {
            let mut seen = std::collections::HashSet::with_capacity(members.len());
            for (k, x) in members {
                if !seen.insert(k.as_str()) {
                    return Err(format!("setup has a duplicate member {path}.{k}"));
                }
                check_types(x, &format!("{path}.{k}"), depth + 1)?;
            }
        }
        Value::Array(items) => {
            for (i, x) in items.iter().enumerate() {
                check_types(x, &format!("{path}[{i}]"), depth + 1)?;
            }
        }
        Value::String(_) => {}
        Value::Integer(n) => {
            if n.unsigned_abs() >= INTEGER_LIMIT as u64 {
                return Err(format!(
                    "setup integer {path} must be below 2^53 in magnitude"
                ));
            }
        }
    }
    Ok(())
}

fn member<'a>(members: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    members.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn decimal(
    v: Option<&Value>,
    path: &str,
    required: bool,
    positive: bool,
) -> Result<Option<String>, String> {
    match v {
        None if required => Err(format!("setup needs {path} (a normalized decimal string)")),
        None => Ok(None),
        Some(Value::String(s)) if is_normalized_decimal(s) => {
            if positive && (s.starts_with('-') || s.bytes().all(|b| b == b'0' || b == b'.')) {
                return Err(format!("setup {path} must be positive, got \"{s}\""));
            }
            Ok(Some(s.clone()))
        }
        Some(Value::String(s)) => Err(format!(
            "setup {path} must be a normalized decimal string (optional minus, no exponent, no leading zeros, no \
             trailing fractional zeros or point), got \"{s}\""
        )),
        Some(_) => Err(format!("setup {path} must be a normalized decimal string")),
    }
}

fn integer(v: Option<&Value>, path: &str) -> Result<i64, String> {
    match v {
        Some(Value::Integer(n)) => Ok(*n),
        Some(_) => Err(format!("setup {path} must be an integer")),
        None => Err(format!("setup needs {path} (an integer)")),
    }
}

fn optional_string(v: Option<&Value>, path: &str) -> Result<(), String> {
    match v {
        None | Some(Value::String(_)) => Ok(()),
        Some(_) => Err(format!("setup {path} must be a string")),
    }
}

/// Validates a setup and returns its roles in canonical order.
///
/// - Values are objects, arrays, strings and integers below 2^53 in magnitude; no duplicate member names.
/// - `roles` is a non-empty object of role name to role object. Each role needs `rate_hz` (a positive normalized
///   decimal string), `buffer_samples` (1..4194304, the indicator limit) and `pretrigger_samples` (0..buffer_samples); `channel`,
///   `unit` and `source` are strings when present, `quantum` a positive normalized decimal string.
/// - `trigger`, when present, is an object whose `level` and `hysteresis` are normalized decimal strings when
///   present.
/// - Other members are allowed (they are part of the fingerprint) within the restricted shape.
pub fn validate_setup(setup: &Value) -> Result<Vec<Role>, String> {
    check_types(setup, "setup", 0)?;
    let Value::Object(top) = setup else {
        return Err("setup must be a JSON object".into());
    };
    let Some(Value::Object(roles)) = member(top, "roles") else {
        return Err("setup needs roles: an object of role name to role setup".into());
    };
    if roles.is_empty() {
        return Err("setup roles must not be empty".into());
    }
    let mut out = Vec::with_capacity(roles.len());
    for (name, role) in roles {
        let path = format!("roles.{name}");
        if name.is_empty() {
            return Err("setup role names must not be empty".into());
        }
        let Value::Object(r) = role else {
            return Err(format!("setup {path} must be an object"));
        };
        let rate_hz =
            decimal(member(r, "rate_hz"), &format!("{path}.rate_hz"), true, true)?.unwrap();
        decimal(
            member(r, "quantum"),
            &format!("{path}.quantum"),
            false,
            true,
        )?;
        for key in ["channel", "unit", "source"] {
            optional_string(member(r, key), &format!("{path}.{key}"))?;
        }
        let buffer_samples = integer(
            member(r, "buffer_samples"),
            &format!("{path}.buffer_samples"),
        )?;
        if !(1..=MAX_BUFFER_SAMPLES).contains(&buffer_samples) {
            return Err(format!(
                "setup {path}.buffer_samples must be 1..{MAX_BUFFER_SAMPLES} (the indicator limit per capture recording)"
            ));
        }
        let pretrigger_samples = integer(
            member(r, "pretrigger_samples"),
            &format!("{path}.pretrigger_samples"),
        )?;
        if !(0..=buffer_samples).contains(&pretrigger_samples) {
            return Err(format!(
                "setup {path}.pretrigger_samples must be 0..buffer_samples"
            ));
        }
        out.push(Role {
            name: name.clone(),
            rate_hz,
            buffer_samples,
            pretrigger_samples,
        });
    }
    match member(top, "trigger") {
        None => {}
        Some(Value::Object(t)) => {
            decimal(member(t, "level"), "trigger.level", false, false)?;
            decimal(member(t, "hysteresis"), "trigger.hysteresis", false, false)?;
        }
        Some(_) => return Err("setup trigger must be an object".into()),
    }
    out.sort_by(|a, b| utf16_order(&a.name, &b.name));
    Ok(out)
}

/// RFC 8785 property order: by UTF-16 code units, not by code points or UTF-8 bytes.
pub fn utf16_order(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_value(out: &mut String, v: &Value) {
    match v {
        Value::Object(members) => {
            let mut sorted: Vec<&(String, Value)> = members.iter().collect();
            sorted.sort_by(|a, b| utf16_order(&a.0, &b.0));
            out.push('{');
            for (i, (k, x)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(out, k);
                out.push(':');
                write_value(out, x);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, x);
            }
            out.push(']');
        }
        Value::String(s) => write_string(out, s),
        Value::Integer(n) => {
            let _ = write!(out, "{n}");
        }
    }
}

/// The RFC 8785 canonical JSON of a restricted value (integers below 2^53 serialize as their decimal digits, as
/// ECMAScript does). Does not validate; call [`validate_setup`] first.
pub fn canonical(v: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, v);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> Value {
        Value::String(x.into())
    }
    fn obj(m: &[(&str, Value)]) -> Value {
        Value::Object(m.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    }
    fn role(rate: &str, n: i64, pre: i64) -> Value {
        obj(&[
            ("rate_hz", s(rate)),
            ("buffer_samples", Value::Integer(n)),
            ("pretrigger_samples", Value::Integer(pre)),
        ])
    }

    #[test]
    fn normalized_decimals() {
        for ok in [
            "0",
            "1",
            "25600",
            "0.001",
            "-1.5",
            "8333.3333",
            "-0.5",
            "10",
        ] {
            assert!(is_normalized_decimal(ok), "{ok}");
        }
        for bad in [
            "", "-", "-0", "-0.0", "0.0", "1.0", "1.", ".5", "01", "00", "1e3", "+1", "1.50", " 1",
            "1 ", "0x10", "NaN", "Infinity", "1,5", "--1", "١",
        ] {
            assert!(!is_normalized_decimal(bad), "{bad}");
        }
    }

    #[test]
    fn canonical_strings_by_hand() {
        // Hand-written expectations (RFC 8785 sections 3.2.2.2 and 3.2.3).
        let v = obj(&[
            ("z", Value::Integer(-3)),
            ("a", Value::Array(vec![Value::Integer(0), s("x")])),
            ("\u{e9}", s("caf\u{e9}")),
            ("q", s("a\"b\\c\u{8}\t\n\u{c}\r\u{1}\u{1f}\u{7f}\u{2028}")),
        ]);
        assert_eq!(
            canonical(&v),
            "{\"a\":[0,\"x\"],\"q\":\"a\\\"b\\\\c\\b\\t\\n\\f\\r\\u0001\\u001f\u{7f}\u{2028}\",\"z\":-3,\"\u{e9}\":\"caf\u{e9}\"}"
        );
        // UTF-16 order puts U+1F600 (surrogates D83D DE00) before U+FB01; code point order would not.
        let v = obj(&[
            ("\u{fb01}", Value::Integer(1)),
            ("\u{1f600}", Value::Integer(2)),
        ]);
        assert_eq!(canonical(&v), "{\"\u{1f600}\":2,\"\u{fb01}\":1}");
        // Nested objects are sorted, arrays keep their order.
        let v = obj(&[
            (
                "b",
                obj(&[("y", Value::Integer(1)), ("x", Value::Integer(2))]),
            ),
            ("a", Value::Array(vec![])),
        ]);
        assert_eq!(canonical(&v), "{\"a\":[],\"b\":{\"x\":2,\"y\":1}}");
    }

    #[test]
    fn setup_validation() {
        let good = obj(&[
            (
                "roles",
                obj(&[
                    ("ib", role("8000", 8192, 1024)),
                    ("ia", role("25600", 8192, 1024)),
                ]),
            ),
            (
                "trigger",
                obj(&[("level", s("-1.5")), ("edge", s("rising"))]),
            ),
        ]);
        let roles = validate_setup(&good).unwrap();
        assert_eq!(
            roles.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["ia", "ib"]
        );
        assert_eq!(roles[0].rate_hz, "25600");
        let refuse = |v: Value, msg: &str| {
            let e = validate_setup(&v).unwrap_err();
            assert!(e.contains(msg), "{e} does not contain {msg}");
        };
        refuse(s("x"), "must be a JSON object");
        refuse(obj(&[]), "needs roles");
        refuse(obj(&[("roles", obj(&[]))]), "must not be empty");
        refuse(
            obj(&[("roles", obj(&[("a", role("8000.0", 10, 1))]))]),
            "normalized decimal",
        );
        refuse(
            obj(&[("roles", obj(&[("a", role("0", 10, 1))]))]),
            "must be positive",
        );
        refuse(
            obj(&[("roles", obj(&[("a", role("8000", 10, 11))]))]),
            "pretrigger_samples must be",
        );
        refuse(
            obj(&[("roles", obj(&[("a", role("8000", 0, 0))]))]),
            "buffer_samples must be",
        );
        refuse(
            obj(&[("roles", obj(&[("a", role("8000", 4_194_305, 0))]))]),
            "buffer_samples must be",
        );
        assert!(validate_setup(&obj(&[(
            "roles",
            obj(&[("a", role("8000", 4_194_304, 0))])
        )]))
        .is_ok());
        refuse(
            obj(&[
                ("roles", obj(&[("a", role("8000", 10, 1))])),
                ("n", Value::Integer(INTEGER_LIMIT)),
            ]),
            "below 2^53",
        );
        refuse(
            obj(&[
                ("roles", obj(&[("a", role("8000", 10, 1))])),
                ("n", Value::Integer(-INTEGER_LIMIT)),
            ]),
            "below 2^53",
        );
        assert!(validate_setup(&obj(&[
            ("roles", obj(&[("a", role("8000", 10, 1))])),
            ("n", Value::Integer(INTEGER_LIMIT - 1))
        ]))
        .is_ok());
        refuse(
            obj(&[
                ("roles", obj(&[("a", role("8000", 10, 1))])),
                ("trigger", obj(&[("level", s("1e3"))])),
            ]),
            "trigger.level must be a normalized decimal",
        );
        refuse(
            Value::Object(vec![
                ("roles".into(), obj(&[("a", role("8000", 10, 1))])),
                ("x".into(), Value::Integer(1)),
                ("x".into(), Value::Integer(2)),
            ]),
            "duplicate member",
        );
    }
}
