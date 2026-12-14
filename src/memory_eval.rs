//! `todai memory eval`: scores recall against a fixed set of test questions,
//! so a change to keys, cards, thresholds or the guide is measured instead
//! of guessed.
//!
//! The file is markdown, one block per question:
//!
//! ```text
//! ## q1
//! expect: boards/d10
//! question: Can I delete boards from my phone in the web app?
//! try: delete board from phone
//! try: web app delete
//! ```
//!
//! `expect` is the board item that decided it, not a card id, so the test
//! still holds after cards are merged or rewritten: any card created from
//! that item counts. Each `try` is one wording, in the order an agent would
//! try them; the question is found at try N when a card for `expect` is
//! among the first `top` hits of wording N.

use anyhow::{Result, bail};
use todai_memory::{Memory, embed};

#[derive(Debug, PartialEq)]
pub struct Question {
    pub name: String,
    pub expect: (String, String),
    pub question: String,
    pub tries: Vec<String>,
}

pub fn parse(md: &str) -> Result<Vec<Question>> {
    let mut out: Vec<Question> = Vec::new();
    for (n, line) in md.lines().enumerate() {
        let line = line.trim_end();
        if let Some(name) = line.strip_prefix("## ") {
            out.push(Question { name: name.trim().into(), expect: Default::default(), question: String::new(), tries: vec![] });
            continue;
        }
        let Some(q) = out.last_mut() else { continue };
        if let Some(v) = line.strip_prefix("expect:") {
            let Some((b, i)) = v.trim().split_once('/') else {
                bail!("line {}: expect wants BOARD/ITEM, like boards/d10", n + 1)
            };
            q.expect = (b.into(), i.into());
        } else if let Some(v) = line.strip_prefix("question:") {
            q.question = v.trim().into();
        } else if let Some(v) = line.strip_prefix("try:") {
            q.tries.push(v.trim().into());
        }
    }
    for q in &out {
        if q.expect.0.is_empty() || q.tries.is_empty() {
            bail!("{}: needs an `expect:` line and at least one `try:`", q.name);
        }
    }
    Ok(out)
}

/// Where each question was found: `Some(n)` at try n (1-based), `None` if
/// no try found it, plus the top hit's gist of the first try (for misses).
pub struct Outcome<'a> {
    pub q: &'a Question,
    pub found: Option<usize>,
    pub first_hit: Option<String>,
    pub unknown: bool,
}

pub fn run<'a>(m: &mut Memory, qs: &'a [Question], top: usize) -> Result<Vec<Outcome<'a>>> {
    let mut out = Vec::new();
    for q in qs {
        let want = m.cards_from(&q.expect.0, &q.expect.1)?;
        let mut found = None;
        let mut first_hit = None;
        for (i, t) in q.tries.iter().enumerate() {
            let hits = m.recall(std::slice::from_ref(t), embed::default())?;
            if i == 0 {
                first_hit = hits.first().map(|h| format!("{} {}", h.card.id, h.card.gist));
            }
            if hits.iter().take(top).any(|h| want.contains(&h.card.id)) {
                found = Some(i + 1);
                break;
            }
        }
        out.push(Outcome { q, found, first_hit, unknown: want.is_empty() });
    }
    Ok(out)
}

pub fn report(outcomes: &[Outcome], top: usize) -> String {
    let mut s = String::new();
    let n = outcomes.len().max(1);
    let at = |k: usize| outcomes.iter().filter(|o| o.found.is_some_and(|f| f <= k)).count();
    for o in outcomes {
        let (b, i) = &o.q.expect;
        let res = match (o.found, o.unknown) {
            (_, true) => "NO CARD from this item".to_owned(),
            (Some(f), _) => format!("found at try {f}"),
            (None, _) => format!("MISS (first try's top hit: {})", o.first_hit.as_deref().unwrap_or("nothing")),
        };
        s += &format!("{:<5} {:<14} {res}\n", o.q.name, format!("{b}/{i}"));
    }
    let (f1, f3) = (at(1), at(3));
    s += &format!(
        "\n{} questions, a hit = expected card in the top {top}\nfound at try 1: {f1} ({}%)\nfound within 3: {f3} ({}%)\n",
        outcomes.len(),
        f1 * 100 / n,
        f3 * 100 / n
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blocks_and_refuses_incomplete_ones() {
        let qs = parse("# title\nintro\n## q1\nexpect: boards/d10\nquestion: Phone?\ntry: a\ntry: b c\n\n## q2\nexpect: m/d1\ntry: x\n").unwrap();
        assert_eq!(qs.len(), 2);
        assert_eq!(qs[0].expect, ("boards".into(), "d10".into()));
        assert_eq!((qs[0].question.as_str(), qs[0].tries.clone()), ("Phone?", vec!["a".to_owned(), "b c".to_owned()]));
        assert!(parse("## q\ntry: a\n").is_err(), "no expect");
        assert!(parse("## q\nexpect: d10\ntry: a\n").is_err(), "no board");
        assert!(parse("## q\nexpect: b/d1\n").is_err(), "no try");
    }

    #[test]
    fn scores_found_at_and_misses() {
        use todai_memory::{Actor, CardDraft, Class, Source};
        let dir = tempfile::tempdir().unwrap();
        let mut m = Memory::open(&dir.path().join("m.sqlite")).unwrap();
        let src = |item: &str| Some(Source { board: Some("b".into()), item: Some(item.into()), session: None });
        let card = |gist: &str, key: &str| CardDraft {
            class: Some(Class::Context),
            gist: gist.into(),
            context: "c".into(),
            why: "w".into(),
            keys: vec![key.into()],
            ..Default::default()
        };
        m.create(card("archive, no delete", "board deletion"), Actor::Operator, src("d1")).unwrap();
        m.create(card("own embedder", "embedding model"), Actor::Operator, src("d2")).unwrap();
        let qs = parse(
            "## a\nexpect: b/d1\ntry: board deletion\n\
             ## b\nexpect: b/d2\ntry: font rendering\ntry: embedding models\n\
             ## c\nexpect: b/d2\ntry: font rendering\n\
             ## d\nexpect: b/d9\ntry: x\n",
        )
        .unwrap();
        let out = run(&mut m, &qs, 3).unwrap();
        let found: Vec<_> = out.iter().map(|o| (o.found, o.unknown)).collect();
        assert_eq!(found, vec![(Some(1), false), (Some(2), false), (None, false), (None, true)]);
        let r = report(&out, 3);
        assert!(r.contains("found at try 1: 1 (25%)") && r.contains("found within 3: 2 (50%)"), "{r}");
        assert!(r.contains("NO CARD from this item"), "{r}");
    }
}
