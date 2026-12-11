//! Conditions in `if` and `layers`: terms joined by `&`, `|`, `!` and
//! brackets. A term is a name (a modifier, a layer, an app-state word such as
//! `deck1.playing`, or an app control `[Channel1],play`), alone (true while
//! above 0) or compared with `==`, `!=`, `>` or `<`.

use std::collections::BTreeMap;
use std::fmt;

/// A value a modifier or app state has: a number, or a cycle state's name.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
}

impl Value {
    fn truthy(&self) -> bool {
        match self {
            Value::Number(n) => *n > 0.0,
            Value::Text(t) => !t.is_empty(),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => write!(f, "{}", *n as i64),
            Value::Number(n) => write!(f, "{n}"),
            Value::Text(t) => f.write_str(t),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Gt,
    Lt,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    /// `shift`, `deck1.playing`, `[Channel1],play`: true while above 0.
    Name(String),
    Compare(String, Op, Value),
    Not(Box<Condition>),
    And(Vec<Condition>),
    Or(Vec<Condition>),
}

/// Where a condition reads names from. `None` means the name is unknown,
/// which reads as false (the spec's rule for app-state words an app lacks).
pub trait Lookup {
    fn value(&self, name: &str) -> Option<Value>;
}

impl Lookup for BTreeMap<String, Value> {
    fn value(&self, name: &str) -> Option<Value> {
        self.get(name).cloned()
    }
}

impl Condition {
    pub fn parse(text: &str) -> Result<Self, String> {
        let tokens = tokenize(text)?;
        let mut p = Parser { tokens, at: 0 };
        let c = p.or()?;
        if p.at != p.tokens.len() {
            return Err(format!(
                "unexpected {:?} in condition {text:?}",
                p.tokens[p.at]
            ));
        }
        Ok(c)
    }

    /// Reads a version 1 `layer`: `"shift"`, `"m1=2 & m2=0"`.
    pub fn from_v1_layer(layer: &str) -> Result<Self, String> {
        let parts: Vec<Condition> = layer
            .split('&')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| match p.split_once('=') {
                Some((name, v)) => {
                    let v = v.trim();
                    let value = v
                        .parse::<f64>()
                        .map(Value::Number)
                        .unwrap_or_else(|_| Value::Text(v.to_string()));
                    Condition::Compare(name.trim().to_string(), Op::Eq, value)
                }
                None => Condition::Name(p.to_string()),
            })
            .collect();
        match parts.len() {
            0 => Err("empty layer".into()),
            1 => Ok(parts.into_iter().next().unwrap()),
            _ => Ok(Condition::And(parts)),
        }
    }

    /// How many terms the condition has, with layers expanded: the row
    /// whose condition has the most terms wins.
    pub fn terms(&self, layers: &BTreeMap<String, Condition>) -> usize {
        self.terms_inner(layers, 0)
    }

    fn terms_inner(&self, layers: &BTreeMap<String, Condition>, depth: usize) -> usize {
        match self {
            Condition::Name(n) => match layers.get(n) {
                Some(l) if depth < 16 => l.terms_inner(layers, depth + 1),
                _ => 1,
            },
            Condition::Compare(..) => 1,
            Condition::Not(c) => c.terms_inner(layers, depth),
            Condition::And(cs) | Condition::Or(cs) => {
                cs.iter().map(|c| c.terms_inner(layers, depth)).sum()
            }
        }
    }

    /// The condition with layer names replaced by their conditions.
    pub fn expand(&self, layers: &BTreeMap<String, Condition>) -> Condition {
        self.expand_inner(layers, 0)
    }

    fn expand_inner(&self, layers: &BTreeMap<String, Condition>, depth: usize) -> Condition {
        match self {
            Condition::Name(n) => match layers.get(n) {
                Some(l) if depth < 16 => l.expand_inner(layers, depth + 1),
                _ => self.clone(),
            },
            Condition::Compare(..) => self.clone(),
            Condition::Not(c) => Condition::Not(Box::new(c.expand_inner(layers, depth))),
            Condition::And(cs) => {
                Condition::And(cs.iter().map(|c| c.expand_inner(layers, depth)).collect())
            }
            Condition::Or(cs) => {
                Condition::Or(cs.iter().map(|c| c.expand_inner(layers, depth)).collect())
            }
        }
    }

    pub fn eval(&self, state: &dyn Lookup, layers: &BTreeMap<String, Condition>) -> bool {
        self.eval_inner(state, layers, 0)
    }

    fn eval_inner(
        &self,
        state: &dyn Lookup,
        layers: &BTreeMap<String, Condition>,
        depth: usize,
    ) -> bool {
        match self {
            Condition::Name(n) => match layers.get(n) {
                Some(l) if depth < 16 => l.eval_inner(state, layers, depth + 1),
                Some(_) => false,
                None => state.value(n).is_some_and(|v| v.truthy()),
            },
            Condition::Compare(n, op, want) => {
                let Some(have) = state.value(n) else {
                    return false;
                };
                match (op, &have, want) {
                    (Op::Eq, a, b) => same(a, b),
                    (Op::Ne, a, b) => !same(a, b),
                    (Op::Gt, Value::Number(a), Value::Number(b)) => a > b,
                    (Op::Lt, Value::Number(a), Value::Number(b)) => a < b,
                    _ => false,
                }
            }
            Condition::Not(c) => !c.eval_inner(state, layers, depth),
            Condition::And(cs) => cs.iter().all(|c| c.eval_inner(state, layers, depth)),
            Condition::Or(cs) => cs.iter().any(|c| c.eval_inner(state, layers, depth)),
        }
    }

    /// Every name the condition reads, layers not expanded.
    pub fn names(&self) -> Vec<&str> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            Condition::Name(n) | Condition::Compare(n, ..) => out.push(n),
            Condition::Not(c) => c.collect(out),
            Condition::And(cs) | Condition::Or(cs) => cs.iter().for_each(|c| c.collect(out)),
        }
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => (x - y).abs() < 1e-9,
        (Value::Text(x), Value::Text(y)) => x == y,
        (Value::Number(x), Value::Text(y)) | (Value::Text(y), Value::Number(x)) => {
            y.parse::<f64>().is_ok_and(|y| (x - y).abs() < 1e-9)
        }
    }
}

impl fmt::Display for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn inner(c: &Condition, f: &mut fmt::Formatter<'_>, parent_and: bool) -> fmt::Result {
            match c {
                Condition::Name(n) => f.write_str(n),
                Condition::Compare(n, op, v) => {
                    let op = match op {
                        Op::Eq => "==",
                        Op::Ne => "!=",
                        Op::Gt => ">",
                        Op::Lt => "<",
                    };
                    write!(f, "{n} {op} {v}")
                }
                Condition::Not(c) => {
                    f.write_str("!")?;
                    match **c {
                        Condition::Name(_) => inner(c, f, false),
                        _ => {
                            f.write_str("(")?;
                            inner(c, f, false)?;
                            f.write_str(")")
                        }
                    }
                }
                Condition::And(cs) => join(cs, " & ", f, true),
                Condition::Or(cs) => {
                    if parent_and {
                        f.write_str("(")?;
                    }
                    join(cs, " | ", f, false)?;
                    if parent_and {
                        f.write_str(")")?;
                    }
                    Ok(())
                }
            }
        }
        fn join(cs: &[Condition], sep: &str, f: &mut fmt::Formatter<'_>, and: bool) -> fmt::Result {
            for (i, c) in cs.iter().enumerate() {
                if i > 0 {
                    f.write_str(sep)?;
                }
                inner(c, f, and)?;
            }
            Ok(())
        }
        inner(self, f, false)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Name(String),
    Value(String),
    Op(Op),
    And,
    Or,
    Not,
    Open,
    Close,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' => i += 1,
            '&' => {
                out.push(Token::And);
                i += if chars.get(i + 1) == Some(&'&') { 2 } else { 1 };
            }
            '|' => {
                out.push(Token::Or);
                i += if chars.get(i + 1) == Some(&'|') { 2 } else { 1 };
            }
            '(' => {
                out.push(Token::Open);
                i += 1;
            }
            ')' => {
                out.push(Token::Close);
                i += 1;
            }
            '!' if chars.get(i + 1) == Some(&'=') => {
                out.push(Token::Op(Op::Ne));
                i += 2;
            }
            '!' => {
                out.push(Token::Not);
                i += 1;
            }
            '=' => {
                out.push(Token::Op(Op::Eq));
                i += if chars.get(i + 1) == Some(&'=') { 2 } else { 1 };
            }
            '>' => {
                out.push(Token::Op(Op::Gt));
                i += 1;
            }
            '<' => {
                out.push(Token::Op(Op::Lt));
                i += 1;
            }
            '\'' | '"' => {
                let end = chars[i + 1..]
                    .iter()
                    .position(|&d| d == c)
                    .ok_or_else(|| format!("unclosed quote in condition {text:?}"))?;
                out.push(Token::Value(chars[i + 1..i + 1 + end].iter().collect()));
                i += end + 2;
            }
            '[' => {
                // An app control: [Group],key
                let mut depth = 0;
                let mut close = None;
                for (k, &d) in chars[i..].iter().enumerate() {
                    if d == '[' {
                        depth += 1;
                    } else if d == ']' {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(k);
                            break;
                        }
                    }
                }
                let close = close.ok_or_else(|| format!("unclosed [ in condition {text:?}"))?;
                let mut j = i + close + 1;
                if chars.get(j) == Some(&',') {
                    j += 1;
                    while j < chars.len() && (chars[j].is_alphanumeric() || "_.".contains(chars[j]))
                    {
                        j += 1;
                    }
                }
                out.push(Token::Name(chars[i..j].iter().collect()));
                i = j;
            }
            c if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' => {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || "_.-".contains(chars[i])) {
                    i += 1;
                }
                out.push(Token::Name(chars[start..i].iter().collect()));
            }
            _ => return Err(format!("unexpected {c:?} in condition {text:?}")),
        }
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn or(&mut self) -> Result<Condition, String> {
        let mut parts = vec![self.and()?];
        while self.peek() == Some(&Token::Or) {
            self.at += 1;
            parts.push(self.and()?);
        }
        Ok(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Condition::Or(parts)
        })
    }

    fn and(&mut self) -> Result<Condition, String> {
        let mut parts = vec![self.unary()?];
        while self.peek() == Some(&Token::And) {
            self.at += 1;
            parts.push(self.unary()?);
        }
        Ok(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Condition::And(parts)
        })
    }

    fn unary(&mut self) -> Result<Condition, String> {
        match self.peek() {
            Some(Token::Not) => {
                self.at += 1;
                Ok(Condition::Not(Box::new(self.unary()?)))
            }
            Some(Token::Open) => {
                self.at += 1;
                let c = self.or()?;
                if self.peek() != Some(&Token::Close) {
                    return Err("missing )".into());
                }
                self.at += 1;
                Ok(c)
            }
            Some(Token::Name(_)) => {
                let Some(Token::Name(n)) = self.tokens.get(self.at).cloned() else {
                    unreachable!()
                };
                self.at += 1;
                if let Some(Token::Op(op)) = self.peek().cloned() {
                    self.at += 1;
                    let v = match self.tokens.get(self.at).cloned() {
                        Some(Token::Name(v)) | Some(Token::Value(v)) => v,
                        other => {
                            return Err(format!("expected a value after {n}, found {other:?}"))
                        }
                    };
                    self.at += 1;
                    let value = v
                        .parse::<f64>()
                        .map(Value::Number)
                        .unwrap_or(Value::Text(v));
                    Ok(Condition::Compare(n, op, value))
                } else {
                    Ok(Condition::Name(n))
                }
            }
            other => Err(format!("expected a name, found {other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn parses_and_prints() {
        for t in [
            "shift",
            "padmode == loops & shift",
            "!shift",
            "a | b & c",
            "(a | b) & c",
            "deck1.playing & [Channel1],loop_enabled > 0",
            "[EqualizerRack1_[Channel1]_Effect1],parameter3 > 0.5",
            "m1 == 2 & m2 == 0",
            "!(a & b)",
        ] {
            let c = Condition::parse(t).unwrap();
            assert_eq!(Condition::parse(&c.to_string()).unwrap(), c, "{t}");
        }
        assert!(Condition::parse("a &").is_err());
        assert!(Condition::parse("(a").is_err());
        assert!(Condition::parse("a == ").is_err());
    }

    #[test]
    fn evaluates() {
        let layers = BTreeMap::new();
        let s = state(&[
            ("shift", Value::Number(1.0)),
            ("padmode", Value::Text("loops".into())),
            ("deck_left", Value::Number(3.0)),
        ]);
        let t = |c: &str| Condition::parse(c).unwrap().eval(&s, &layers);
        assert!(t("shift"));
        assert!(t("padmode == loops & shift"));
        assert!(!t("padmode == hotcues"));
        assert!(t("deck_left == 3 & deck_left > 2 & deck_left < 4"));
        assert!(t("!unknown"));
        assert!(!t("unknown"));
        assert!(!t("unknown == 0"));
        assert!(t("padmode != rolls"));
    }

    #[test]
    fn layers_expand_for_terms_and_eval() {
        let mut layers = BTreeMap::new();
        layers.insert(
            "loops".to_string(),
            Condition::parse("padmode == loops").unwrap(),
        );
        layers.insert(
            "loops_shift".to_string(),
            Condition::parse("loops & shift").unwrap(),
        );
        let c = Condition::parse("loops_shift").unwrap();
        assert_eq!(c.terms(&layers), 2);
        assert_eq!(
            Condition::parse("loops_shift & deck1.playing")
                .unwrap()
                .terms(&layers),
            3
        );
        let s = state(&[
            ("shift", Value::Number(1.0)),
            ("padmode", Value::Text("loops".into())),
        ]);
        assert!(c.eval(&s, &layers));
        // A layer that names itself doesn't loop forever.
        layers.insert("me".to_string(), Condition::parse("me").unwrap());
        assert!(!Condition::parse("me").unwrap().eval(&s, &layers));
    }

    #[test]
    fn version_1_layers() {
        assert_eq!(
            Condition::from_v1_layer("m1=2 & m2=0").unwrap().to_string(),
            "m1 == 2 & m2 == 0"
        );
        assert_eq!(
            Condition::from_v1_layer("shift").unwrap().to_string(),
            "shift"
        );
        assert_eq!(
            Condition::from_v1_layer("decks=4").unwrap().to_string(),
            "decks == 4"
        );
    }
}
