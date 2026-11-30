//! Prompt templates with `{{variables}}`.
//!
//! Syntax:
//! - `{{name}}` is a required variable.
//! - `{{name:default text}}` falls back to `default text` when no value is given.
//! - Names may contain letters, digits, `_`, `-` and `.`; surrounding spaces are
//!   ignored. Anything else inside braces is kept as literal text, so code like
//!   `{{ x + y }}` in a prompt body survives untouched.

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment<'a> {
    Text(&'a str),
    Var { name: &'a str, default: Option<&'a str> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable<'a> {
    pub name: &'a str,
    pub default: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("missing values for: {}", .0.join(", "))]
pub struct MissingVars(pub Vec<String>);

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

pub fn parse(src: &str) -> Vec<Segment<'_>> {
    let mut out = Vec::new();
    let mut rest = src;
    let mut text_start = 0usize; // offset into `src` of pending literal text
    let mut pos = 0usize; // offset into `src` of `rest`

    while let Some(open) = rest.find("{{") {
        let after_open = &rest[open + 2..];
        let Some(close) = after_open.find("}}") else { break };
        let inner = &after_open[..close];
        let (raw_name, default) = match inner.split_once(':') {
            Some((n, d)) => (n, Some(d)),
            None => (inner, None),
        };
        let name = raw_name.trim();
        let consumed = open + 2 + close + 2;
        if valid_name(name) {
            let var_start = pos + open;
            if var_start > text_start {
                out.push(Segment::Text(&src[text_start..var_start]));
            }
            out.push(Segment::Var { name, default });
            text_start = pos + consumed;
            pos += consumed;
            rest = &rest[consumed..];
        } else {
            // Not a variable: skip past this `{{` and keep it as text.
            pos += open + 2;
            rest = &rest[open + 2..];
        }
    }
    if text_start < src.len() {
        out.push(Segment::Text(&src[text_start..]));
    }
    out
}

/// Unique variables in first-seen order. A later default fills in an earlier
/// occurrence that had none.
pub fn variables(src: &str) -> Vec<Variable<'_>> {
    let mut out: Vec<Variable<'_>> = Vec::new();
    for seg in parse(src) {
        if let Segment::Var { name, default } = seg {
            match out.iter_mut().find(|v| v.name == name) {
                Some(v) if v.default.is_none() => v.default = default,
                Some(_) => {}
                None => out.push(Variable { name, default }),
            }
        }
    }
    out
}

/// Fill the template. Empty strings in `values` count as missing so a blank
/// form field falls back to the default instead of erasing it.
pub fn render(src: &str, values: &HashMap<String, String>) -> Result<String, MissingVars> {
    let vars = variables(src);
    let lookup = |name: &str| -> Option<String> {
        values
            .get(name)
            .filter(|v| !v.is_empty())
            .cloned()
            .or_else(|| vars.iter().find(|v| v.name == name)?.default.map(str::to_owned))
    };

    let missing: Vec<String> =
        vars.iter().filter(|v| lookup(v.name).is_none()).map(|v| v.name.to_owned()).collect();
    if !missing.is_empty() {
        return Err(MissingVars(missing));
    }

    let mut out = String::with_capacity(src.len());
    for seg in parse(src) {
        match seg {
            Segment::Text(t) => out.push_str(t),
            Segment::Var { name, .. } => out.push_str(&lookup(name).unwrap_or_default()),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn parses_vars_and_defaults() {
        let v = variables("Hi {{ name }}, write in {{lang:English}}. Again {{name}}.");
        assert_eq!(
            v,
            vec![
                Variable { name: "name", default: None },
                Variable { name: "lang", default: Some("English") },
            ]
        );
    }

    #[test]
    fn non_variable_braces_stay_literal() {
        let src = "code: {{ a + b }} and {{x}}";
        assert_eq!(variables(src), vec![Variable { name: "x", default: None }]);
        assert_eq!(render(src, &vals(&[("x", "1")])).unwrap(), "code: {{ a + b }} and 1");
    }

    #[test]
    fn unterminated_is_text() {
        assert_eq!(render("open {{name", &HashMap::new()).unwrap(), "open {{name");
    }

    #[test]
    fn render_uses_defaults_and_reports_missing() {
        let src = "{{who}} speaks {{lang:English}}";
        assert_eq!(render(src, &vals(&[("who", "Ana")])).unwrap(), "Ana speaks English");
        assert_eq!(render(src, &vals(&[("who", "Ana"), ("lang", "")])).unwrap(), "Ana speaks English");
        assert_eq!(render(src, &HashMap::new()), Err(MissingVars(vec!["who".into()])));
    }

    #[test]
    fn default_may_contain_colons() {
        assert_eq!(render("{{t:a:b}}", &HashMap::new()).unwrap(), "a:b");
    }
}
