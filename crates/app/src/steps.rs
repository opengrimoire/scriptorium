//! Moves between the quarters and the companies while a dialog shows one of them.

use gpui::{Action, App, IntoElement, ParentElement, SharedString, Styled, Window, div};
use scriptorium_protocol::{
    Catalog, Company, Quarter, Region, ReportKey, ReportState, SourceId, Target,
};

use crate::assets::Icon;
use crate::language::texts;
use crate::theme::u;
use crate::ui::{Button, TextStyles};

/// A step to what is beside a quarter on the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = scriptorium, no_json)]
pub enum Step {
    /// The quarter before, of the same company.
    Earlier,
    /// The next quarter of the same company.
    Later,
    /// The company above, in the same quarter.
    Above,
    /// The company below, in the same quarter.
    Below,
}

/// One quarter of a company, as a dialog shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    /// A report that is here.
    Report(ReportKey),
    /// A quarter without a report here.
    Quarter(SourceId, Target),
}

impl Spot {
    /// The company and the quarter.
    pub fn target(&self, catalog: &Catalog) -> Option<(SourceId, Target)> {
        match self {
            Self::Report(key) => {
                let company = catalog.company(&key.source, &key.company)?;
                let report = company
                    .reports
                    .iter()
                    .find(|report| report.id == key.report)?;
                let target = Target {
                    company: key.company.clone(),
                    quarter: report.quarter,
                };
                Some((key.source.clone(), target))
            }
            Self::Quarter(source, target) => Some((source.clone(), target.clone())),
        }
    }

    /// Where a step leads, or none if there is nothing more in that direction.
    pub fn after(&self, step: Step, catalog: &Catalog) -> Option<Self> {
        let (source, target) = self.target(catalog)?;
        let companies: Vec<(&Region, &Company)> = catalog
            .regions
            .iter()
            .flat_map(|region| {
                region
                    .companies
                    .iter()
                    .map(move |company| (region, company))
            })
            .collect();
        let now = companies.iter().position(|(region, company)| {
            region.source == source && company.id == target.company
        })?;
        let (region, company) = companies[now];
        let known = |(region, company): &&(&Region, &Company)| {
            catalog.state(region, company, target.quarter).is_some()
        };
        let beside = match step {
            Step::Earlier | Step::Later => {
                let later = step == Step::Later;
                let here = reports_here(region, company, target.quarter);
                if let Some(place) = here.iter().position(|spot| spot == self) {
                    let next = if later {
                        place.checked_add(1)
                    } else {
                        place.checked_sub(1)
                    };
                    if let Some(spot) = next.and_then(|next| here.get(next)) {
                        return Some(spot.clone());
                    }
                }
                let quarter = quarter_beside(catalog, region, company, target.quarter, later)?;
                return Some(spot_at(region, company, quarter));
            }
            Step::Above => companies[..now].iter().rev().find(known),
            Step::Below => companies[now + 1..].iter().find(known),
        };
        beside.map(|(region, company)| spot_at(region, company, target.quarter))
    }
}

/// What a dialog shows of a quarter: its first report that is here, or what is known of it.
pub fn spot_at(region: &Region, company: &Company, quarter: Quarter) -> Spot {
    reports_here(region, company, quarter)
        .into_iter()
        .next()
        .unwrap_or_else(|| {
            Spot::Quarter(
                region.source.clone(),
                Target {
                    company: company.id.clone(),
                    quarter,
                },
            )
        })
}

/// The reports of a quarter that are here.
fn reports_here(region: &Region, company: &Company, quarter: Quarter) -> Vec<Spot> {
    company
        .reports_of(quarter)
        .filter(|report| report.state != ReportState::Available)
        .map(|report| {
            Spot::Report(ReportKey {
                source: region.source.clone(),
                company: company.id.clone(),
                report: report.id.clone(),
            })
        })
        .collect()
}

/// The closest quarter before or after another one that the map shows for a company.
fn quarter_beside(
    catalog: &Catalog,
    region: &Region,
    company: &Company,
    from: Quarter,
    later: bool,
) -> Option<Quarter> {
    let known = || {
        company
            .reports
            .iter()
            .map(|report| report.quarter)
            .chain(company.next.as_ref().map(|next| next.quarter))
            .chain(catalog.unlisted(region).map(|quarters| quarters.start))
    };
    let (first, last) = (known().min()?, known().max()?);
    let step = if later { 1 } else { -1 };
    std::iter::successors(from.plus(step), |quarter| quarter.plus(step))
        .take_while(|quarter| (first..=last).contains(quarter))
        .find(|quarter| catalog.state(region, company, *quarter).is_some())
}

/// The steps that lead somewhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ways {
    earlier: bool,
    later: bool,
    above: bool,
    below: bool,
}

impl Ways {
    /// The steps from a quarter.
    pub fn of(spot: &Spot, catalog: &Catalog) -> Self {
        let leads = |step| spot.after(step, catalog).is_some();
        Self {
            earlier: leads(Step::Earlier),
            later: leads(Step::Later),
            above: leads(Step::Above),
            below: leads(Step::Below),
        }
    }
}

/// The company and the quarter of a dialog, with a button for each step. The buttons of the companies are first, so
/// that a longer name does not move them.
pub fn heading(company: SharedString, quarter: Quarter, ways: Ways, cx: &App) -> impl IntoElement {
    let texts = texts(cx);
    let button = |id: &'static str, icon, name: &str, keys: &str, step: Step, leads: bool| {
        Button::icon(id, icon, format!("{name} ({keys})"))
            .disabled(!leads)
            .on_press(move |_, window: &mut Window, cx: &mut App| {
                window.dispatch_action(Box::new(step), cx);
            })
    };
    div()
        .flex()
        .min_w_0()
        .items_center()
        .gap(u(8.0))
        .child(
            div()
                .flex()
                .flex_none()
                .child(button(
                    "above",
                    Icon::Up,
                    texts.above,
                    "Ctrl+↑",
                    Step::Above,
                    ways.above,
                ))
                .child(button(
                    "below",
                    Icon::Down,
                    texts.below,
                    "Ctrl+↓",
                    Step::Below,
                    ways.below,
                )),
        )
        .child(div().title().min_w_0().truncate().child(company))
        .child(button(
            "earlier",
            Icon::Previous,
            texts.earlier,
            "←",
            Step::Earlier,
            ways.earlier,
        ))
        .child(
            div()
                .title()
                .flex_none()
                .numbers()
                .child(quarter.to_string()),
        )
        .child(button(
            "later",
            Icon::Next,
            texts.later,
            "→",
            Step::Later,
            ways.later,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::catalog;

    fn spot(source: &str, company: &str, quarter: &str) -> Spot {
        let catalog = catalog();
        let region = catalog
            .regions
            .iter()
            .find(|region| region.source == source)
            .expect("a region");
        let company = catalog.company(source, company).expect("a company");
        spot_at(region, company, quarter.parse().expect("a quarter"))
    }

    fn walk(from: &Spot, step: Step) -> Vec<(String, String, bool)> {
        let catalog = catalog();
        std::iter::successors(from.after(step, &catalog), |spot| {
            spot.after(step, &catalog)
        })
        .map(|spot| {
            let (_, target) = spot.target(&catalog).expect("a target");
            (
                target.company,
                target.quarter.to_string(),
                matches!(spot, Spot::Report(_)),
            )
        })
        .collect()
    }

    fn found(list: &[(&str, &str, bool)]) -> Vec<(String, String, bool)> {
        list.iter()
            .map(|(company, quarter, here)| ((*company).to_owned(), (*quarter).to_owned(), *here))
            .collect()
    }

    #[test]
    fn quarters_follow_each_other_as_on_the_map() {
        assert_eq!(
            walk(&spot("first", "alfa", "2024-Q3"), Step::Later),
            found(&[
                ("alfa", "2024-Q4", true),
                ("alfa", "2025-Q1", false),
                ("alfa", "2025-Q2", true),
                ("alfa", "2025-Q3", false),
            ])
        );
        assert_eq!(
            walk(&spot("first", "beta", "2025-Q3"), Step::Earlier),
            found(&[("beta", "2025-Q2", true), ("beta", "2025-Q1", true)])
        );
    }

    #[test]
    fn companies_follow_each_other_in_the_same_quarter() {
        // Beta has nothing in that quarter, and the next region follows.
        assert_eq!(
            walk(&spot("first", "alfa", "2024-Q4"), Step::Below),
            found(&[("gama", "2024-Q4", false)])
        );
        assert_eq!(
            walk(&spot("second", "gama", "2025-Q2"), Step::Above),
            found(&[("beta", "2025-Q2", true), ("alfa", "2025-Q2", true)])
        );
        assert_eq!(walk(&spot("first", "alfa", "2025-Q2"), Step::Above), []);
    }

    #[test]
    fn all_the_reports_of_a_quarter_have_a_place() {
        let mut catalog = catalog();
        let company = &mut catalog.regions[0].companies[0];
        let mut second = company.reports[1].clone();
        second.id = "second".to_owned();
        company.reports.insert(2, second);
        let first = spot("first", "alfa", "2024-Q4");
        let second = first.after(Step::Later, &catalog).expect("a report");
        assert!(matches!(&second, Spot::Report(key) if key.report == "second"));
        assert_eq!(second.after(Step::Earlier, &catalog), Some(first));
        let quarter = second.after(Step::Later, &catalog);
        assert_eq!(quarter, Some(spot("first", "alfa", "2025-Q1")));
    }
}
