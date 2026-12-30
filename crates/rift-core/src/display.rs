//! Read-only interpretation of controller evidence for people and observers.
//! The controller and archived results retain provisional claims for proof goals.
use crate::{
    bounds::{Bound, Finite, Gap, ObjectiveSense, relative_gap},
    claim::TrustLevel,
    event::Lane,
    result::SolveResult,
    state::{AcceptedBound, SolveSnapshot},
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct DisplayBound {
    pub value: Finite,
    pub source: Lane,
    pub trust: TrustLevel,
}

impl From<AcceptedBound> for DisplayBound {
    fn from(b: AcceptedBound) -> Self {
        Self {
            value: b.value,
            source: b.source,
            trust: b.trust,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ProvisionalReport {
    pub dual: Finite,
    pub gap: Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct DisplayBounds {
    pub primal: Option<DisplayBound>,
    pub dual: Option<DisplayBound>,
    pub gap: Gap,
    pub provisional: Option<ProvisionalReport>,
}

impl DisplayBounds {
    fn project(
        sense: ObjectiveSense,
        no_verify: bool,
        primal: Option<DisplayBound>,
        dual: Option<DisplayBound>,
        gap: Gap,
        baseline: Option<DisplayBound>,
    ) -> Self {
        let mut view = Self {
            primal,
            dual,
            gap,
            provisional: None,
        };
        if !no_verify && let Some(report) = dual.filter(|d| d.trust == TrustLevel::AgentReported) {
            view.provisional = Some(ProvisionalReport {
                dual: report.value,
                gap,
            });
            view.dual = baseline.filter(|d| d.trust == TrustLevel::SolverReported);
            // Unknown may indicate an unresolved conflict. Recompute only after
            // changing the displayed bound. Keep exact certified gaps untouched.
            if gap != Gap::Unknown {
                let normalize = |b: Option<DisplayBound>| -> Bound {
                    b.and_then(|x| sense.normalize(x.value.get()).try_into().ok())
                        .into()
                };
                view.gap = relative_gap(normalize(primal), normalize(view.dual));
            }
        }
        if view.primal.is_none() || view.dual.is_none() {
            view.gap = Gap::Unknown;
        }
        view
    }
}

impl SolveSnapshot {
    pub fn display_bounds(&self) -> DisplayBounds {
        DisplayBounds::project(
            self.objective_sense,
            self.no_verify,
            self.effective.primal.map(|p| p.bound.into()),
            self.effective.dual.map(Into::into),
            self.effective.gap,
            self.baseline.dual.map(Into::into),
        )
    }
}

impl SolveResult {
    pub fn display_bounds(&self) -> DisplayBounds {
        let bound = |value: Option<Finite>, source: Option<Lane>, trust: Option<TrustLevel>| {
            Some(DisplayBound {
                value: value?,
                source: source?,
                trust: trust?,
            })
        };
        DisplayBounds::project(
            self.objective_sense,
            self.no_verify,
            bound(self.primal_bound, self.primal_source, self.primal_trust),
            bound(self.dual_bound, self.dual_source, self.dual_trust),
            self.gap,
            self.baseline.dual_bound.map(|value| DisplayBound {
                value,
                source: Lane::Baseline,
                trust: TrustLevel::SolverReported,
            }),
        )
    }
}
