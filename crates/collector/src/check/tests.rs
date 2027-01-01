use jiff::civil::date;

use super::*;

const RULES: &str = r#"
balance = { assets = "Assets", others = "Others" }
[[sums]]
total = "Profit"
add = ["Sales", "Gains"]
subtract = ["Costs"]
[[changes]]
balance = "Cash"
change = "CashChange"
"#;

fn rules() -> Rules {
    Rules::read("a test", RULES).unwrap()
}

/// The end of a quarter, or the quarter itself for a name that ends with `*`.
fn fact(tag: &str, value: &str) -> RawFact {
    let is_range = tag.ends_with('*');
    RawFact {
        namespace: "t".to_owned(),
        tag: tag.trim_end_matches('*').to_owned(),
        dimensions: String::new(),
        unit: Some("MXN".to_owned()),
        period: Period {
            end: date(2026, 3, 31),
            start: is_range.then(|| date(2026, 1, 1)),
        },
        id: None,
        value: Some(value.to_owned()),
        decimals: Some(-3),
    }
}

fn check(facts: Vec<RawFact>) -> Tally {
    compare(&rules(), &Numbers::new(facts), &[])
}

fn failures(tally: &Tally) -> Vec<(Rule, &str, &str, Option<&str>)> {
    tally
        .findings
        .iter()
        .map(|finding| {
            (
                finding.rule,
                finding.tag.as_str(),
                finding.stated.as_str(),
                finding.expected.as_deref(),
            )
        })
        .collect()
}

#[test]
fn each_rule_finds_its_own_mistake() {
    let start = |value| RawFact {
        period: Period {
            end: date(2025, 12, 31),
            start: None,
        },
        ..fact("Cash", value)
    };
    let good = [
        fact("Assets", "50000"),
        fact("Others", "50000"),
        fact("Profit*", "30000"),
        fact("Sales*", "90000"),
        fact("Gains*", "-10000"),
        fact("Costs*", "50000"),
        start("1000"),
        fact("CashChange*", "-3000"),
        fact("Cash", "-2000"),
    ];
    let tally = check(good.to_vec());
    assert_eq!((tally.passed, tally.failed), (3, 0));
    for (position, value, expected) in [
        (
            0,
            "60000",
            (Rule::Balance, "Assets", "60000", Some("50000")),
        ),
        (4, "10000", (Rule::Sum, "Profit", "30000", Some("50000"))),
        (6, "9000", (Rule::Change, "Cash", "-2000", Some("6000"))),
        (3, "9O000", (Rule::Number, "Sales", "9O000", None)),
    ] {
        let mut wrong = good.to_vec();
        wrong[position].value = Some(value.to_owned());
        let tally = check(wrong);
        assert_eq!(failures(&tally), [expected]);
        assert_eq!(tally.failed, 1);
    }
}

#[test]
fn rounding_is_not_a_mistake() {
    let sum = |profit| {
        check(vec![
            fact("Profit*", profit),
            fact("Sales*", "1000"),
            fact("Gains*", "1000"),
            fact("Costs*", "0"),
        ])
    };
    // Three rounded numbers can be 1,500 away. The empty line adds nothing.
    assert_eq!(sum("3000").failed, 0);
    assert_eq!(sum("4000").failed, 1);
}

#[test]
fn a_total_without_all_its_lines_is_not_compared() {
    let summary = RawFact {
        period: Period {
            end: date(2026, 3, 31),
            start: Some(date(2025, 4, 1)),
        },
        ..fact("Costs*", "5000")
    };
    let facts = |costs: RawFact| {
        vec![
            fact("Profit*", "30000"),
            fact("Sales*", "50000"),
            fact("Gains*", "0"),
            costs,
        ]
    };
    // The report has costs, but not for these days.
    let tally = check(facts(summary.clone()));
    assert_eq!((tally.passed, tally.failed), (0, 0));
    // It says that there are none.
    let empty = RawFact {
        value: None,
        ..fact("Costs*", "")
    };
    assert_eq!(check(facts(empty)).failed, 1);
    // It never names them.
    assert_eq!(check(facts(fact("Unknown*", "1"))).failed, 1);
    assert_eq!(check(vec![fact("Profit*", "30000")]).failed, 0);
}

#[test]
fn a_part_of_the_company_is_not_the_company() {
    let part = |value| RawFact {
        dimensions: "axis=member".to_owned(),
        ..fact("Assets", value)
    };
    let tally = check(vec![
        fact("Assets", "50000"),
        part("20000"),
        fact("Others", "50000"),
    ]);
    assert_eq!((tally.passed, tally.failed), (1, 0));
    assert_eq!(
        failures(&check(vec![part("a lot")])),
        [(Rule::Number, "Assets", "a lot", None)]
    );
}

#[test]
fn a_number_that_comes_twice_must_be_the_same() {
    let exact = RawFact {
        decimals: Some(0),
        ..fact("Assets", "50400")
    };
    let numbers = Numbers::new(vec![exact, fact("Assets", "50000")]);
    assert!(numbers.findings.is_empty());
    let kept = numbers.amounts.values().next().unwrap().value;
    assert_eq!(kept.to_string(), "50400");
    assert_eq!(
        failures(&check(vec![
            fact("Assets", "50000"),
            fact("Assets", "70000")
        ])),
        [(Rule::Repeated, "Assets", "50000", Some("70000"))]
    );
}

#[test]
fn the_newest_earlier_report_decides() {
    let earlier = |value| Numbers::new(vec![fact("Sales*", value)]);
    let (newer, older) = (earlier("70000"), earlier("50000"));
    let known = [
        Earlier {
            report: "newer",
            numbers: &newer,
        },
        Earlier {
            report: "older",
            numbers: &older,
        },
    ];
    let same = compare(
        &rules(),
        &Numbers::new(vec![fact("Sales*", "70000")]),
        &known,
    );
    assert_eq!((same.passed, same.failed), (1, 0));
    let other = compare(
        &rules(),
        &Numbers::new(vec![fact("Sales*", "50000")]),
        &known,
    );
    assert_eq!(other.findings[0].earlier.as_deref(), Some("newer"));
    assert_eq!(other.findings[0].rule, Rule::Earlier);
    assert_eq!((other.failed, other.changed), (0, 1));
}

#[test]
fn many_findings_count_and_only_the_first_ones_stay() {
    let facts = (0..80).map(|_| fact("Sales*", "?")).collect();
    let tally = check(facts);
    assert_eq!((tally.failed, tally.findings.len()), (80, MOST_FINDINGS));
}
