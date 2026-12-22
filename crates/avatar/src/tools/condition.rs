//! When a reaction applies, as an expression over animator parameters.

/// More alternatives than this means a tangle no animator should hold.
const MAX_ALTERNATIVES: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Condition {
    Always,
    Never,
    /// The parameter has this value.
    Is(String, f32),
    Not(Box<Condition>),
    All(Vec<Condition>),
    Any(Vec<Condition>),
}

/// One parameter having, or not having, a value.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Test {
    pub parameter: String,
    pub value: f32,
    pub holds: bool,
}

/// Alternatives of tests that must hold together.
pub(super) type Alternatives = Vec<Vec<Test>>;

impl Condition {
    pub fn not(self) -> Condition {
        match self {
            Condition::Always => Condition::Never,
            Condition::Never => Condition::Always,
            Condition::Not(c) => *c,
            c => Condition::Not(Box::new(c)),
        }
    }

    pub fn all(parts: impl IntoIterator<Item = Condition>) -> Condition {
        let mut kept: Vec<Condition> = Vec::new();
        for c in parts {
            match c {
                Condition::Never => return Condition::Never,
                Condition::Always => {}
                c if kept.contains(&c) => {}
                c => kept.push(c),
            }
        }
        match kept.len() {
            0 => Condition::Always,
            1 => kept.remove(0),
            _ => Condition::All(kept),
        }
    }

    pub fn any(parts: impl IntoIterator<Item = Condition>) -> Condition {
        let inverted = parts.into_iter().map(Condition::not);
        match Condition::all(inverted) {
            Condition::All(parts) => {
                Condition::Any(parts.into_iter().map(Condition::not).collect())
            }
            c => c.not(),
        }
    }

    pub fn holds(&self, value_of: &dyn Fn(&str) -> f32) -> bool {
        match self {
            Condition::Always => true,
            Condition::Never => false,
            Condition::Is(p, v) => (value_of(p) - v).abs() < 0.005,
            Condition::Not(c) => !c.holds(value_of),
            Condition::All(c) => c.iter().all(|c| c.holds(value_of)),
            Condition::Any(c) => c.iter().any(|c| c.holds(value_of)),
        }
    }

    pub fn alternatives(&self) -> Result<Alternatives, String> {
        self.expand(true)
    }

    fn expand(&self, holds: bool) -> Result<Alternatives, String> {
        Ok(match (self, holds) {
            (Condition::Always, true) | (Condition::Never, false) => vec![Vec::new()],
            (Condition::Always, false) | (Condition::Never, true) => Vec::new(),
            (Condition::Is(p, v), _) => vec![vec![Test {
                parameter: p.clone(),
                value: *v,
                holds,
            }]],
            (Condition::Not(c), _) => c.expand(!holds)?,
            (Condition::All(c), true) | (Condition::Any(c), false) => {
                let mut out: Alternatives = vec![Vec::new()];
                for part in c {
                    let part = part.expand(holds)?;
                    let mut joined = Alternatives::new();
                    for a in &out {
                        joined.extend(part.iter().filter_map(|b| join(a, b)));
                    }
                    out = simplify(joined)?;
                }
                out
            }
            (Condition::Any(c), true) | (Condition::All(c), false) => {
                let mut out = Alternatives::new();
                for part in c {
                    out.extend(part.expand(holds)?);
                }
                simplify(out)?
            }
        })
    }
}

/// Both sets of tests at once, unless they contradict each other.
fn join(a: &[Test], b: &[Test]) -> Option<Vec<Test>> {
    let mut out = a.to_vec();
    for t in b {
        let same = || out.iter().filter(|o| o.parameter == t.parameter);
        let contradicts = same().any(|o| match (o.holds, t.holds) {
            (true, true) => o.value != t.value,
            (false, false) => false,
            _ => o.value == t.value,
        });
        if contradicts {
            return None;
        }
        let known = same().any(|o| o == t || (o.holds && !t.holds));
        if !known {
            if t.holds {
                out.retain(|o| o.parameter != t.parameter);
            }
            out.push(t.clone());
        }
    }
    Some(out)
}

/// Leaves out alternatives that need everything a shorter one does.
fn simplify(mut all: Alternatives) -> Result<Alternatives, String> {
    all.sort_by_key(Vec::len);
    let mut kept = Alternatives::new();
    for a in all {
        if !kept.iter().any(|k| k.iter().all(|t| a.contains(t))) {
            kept.push(a);
        }
        if kept.len() > MAX_ALTERNATIVES {
            return Err("too many toggles depend on each other".into());
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is(p: &str, v: f32) -> Condition {
        Condition::Is(p.into(), v)
    }

    #[test]
    fn alternatives_agree_with_the_condition() {
        let c = Condition::any([
            Condition::all([is("a", 1.0), is("b", 2.0).not()]),
            Condition::all([is("a", 1.0), is("b", 3.0), is("c", 1.0)]).not(),
        ]);
        for c in [c.clone(), c.not()] {
            let alternatives = c.alternatives().unwrap();
            for n in 0..32 {
                let value = |p: &str| match p {
                    "a" => (n & 1) as f32,
                    "b" => (n >> 1 & 3) as f32,
                    _ => (n >> 3 & 1) as f32,
                };
                let met = alternatives.iter().any(|a| {
                    a.iter()
                        .all(|t| (value(&t.parameter) == t.value) == t.holds)
                });
                assert_eq!(met, c.holds(&value), "{c:?} for case {n}");
            }
        }
    }

    #[test]
    fn contradictions_and_repeats_disappear() {
        let never = Condition::all([is("a", 1.0), is("a", 2.0)]);
        assert!(never.alternatives().unwrap().is_empty());
        let once = Condition::all([is("a", 1.0), is("a", 2.0).not(), is("a", 1.0)]);
        assert_eq!(once.alternatives().unwrap()[0].len(), 1);
    }
}
