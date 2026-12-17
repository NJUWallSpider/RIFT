//! A candidate may trigger a theorem, but can never support a decision.
use super::{Controller, Effect, FeedbackKind, ProofKind};
use crate::{
    ArtifactId, ClaimId,
    bounds::{Finite, Gap, ObjectiveSense},
    claim::{Claim, ClaimDisposition, FormalBound},
};
use bigdecimal::{BigDecimal as Decimal, ToPrimitive, Zero, num_bigint::BigInt};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProofTarget {
    pub id: ClaimId,
    pub trigger: ClaimId,
    pub anchor: Option<ClaimId>,
    pub kind: ProofKind,
}

impl ProofTarget {
    pub(super) fn submission(&self, artifact: ArtifactId) -> Claim {
        let evidence = Some(artifact);
        match &self.kind {
            ProofKind::Bound(formal) => Claim::DualBound {
                value: formal.decimal.parse::<f64>().unwrap().try_into().unwrap(),
                formal: Some(formal.clone()),
                evidence,
            },
            ProofKind::Infeasible => Claim::Infeasible { evidence },
            ProofKind::Unbounded => Claim::Unbounded { evidence },
        }
    }
}

fn decimal(value: Finite) -> Decimal {
    value.get().to_string().parse().expect("finite decimal")
}

fn reported(claim: &Claim) -> Option<Decimal> {
    let Claim::DualBound { value, formal, .. } = claim else {
        return None;
    };
    let Some(f) = formal else {
        return Some(decimal(*value));
    };
    if f.decimal.len() > 1024 || f.decimal.parse::<f64>().ok() != Some(value.get()) {
        return None;
    }
    let d = f.decimal.parse::<Decimal>().ok()?;
    (d.fractional_digit_count().unsigned_abs() <= 2048).then_some(d)
}

pub(super) struct Witness {
    value: Decimal,
    strict: bool,
}

// MPS and SOL contain finite decimal inputs. GMP returns a reduced fraction,
// whose denominator divides 10^bits. Convert without rounded decimal division.
fn exact_objective(raw: &str) -> Option<Decimal> {
    let Some((a, b)) = raw.split_once('/') else {
        return raw.parse().ok();
    };
    let n = a.parse::<BigInt>().ok()?;
    let d = b.parse::<BigInt>().ok()?;
    if d <= BigInt::from(0) || d.bits() > 65536 {
        return None;
    }
    let scale = d.bits() as u32;
    let scaled = n * BigInt::from(10).pow(scale);
    let q = &scaled / &d;
    (&q * d == scaled).then(|| Decimal::new(q, scale.into()).normalized())
}

impl Controller {
    pub(super) fn witness(
        &self,
        value: Finite,
        raw: Option<&str>,
        strict: bool,
    ) -> Option<Witness> {
        let objective = match raw {
            Some(text) => exact_objective(text)?,
            None => decimal(value), // pre-existing journal
        };
        Some(Witness {
            value: self.norm_decimal(objective),
            strict: strict && raw.is_some(),
        })
    }

    fn strict_best(&self) -> Option<(ClaimId, &Decimal)> {
        self.witnesses
            .iter()
            .filter(|(_, w)| w.strict)
            .map(|(&id, w)| (id, &w.value))
            .min_by_key(|(_, v)| *v)
    }

    // If a floating incumbent crosses a certified optimum by roundoff, prefer
    // the actual strict assignment attaining it, even from the same lane.
    pub(super) fn matching_witness(
        &self,
        p: crate::state::Incumbent,
        dual: crate::state::AcceptedBound,
    ) -> Option<crate::state::Incumbent> {
        if self.witnesses[&p.bound.claim_id].strict || Self::above(dual.value, p.bound.value) {
            return None;
        }
        let (id, value) = self.strict_best()?;
        let d = self.norm_decimal(reported(&self.ledger[&dual.claim_id].claim)?);
        if &d != value || d < self.witnesses[&p.bound.claim_id].value {
            return None;
        }
        let record = &self.ledger[&id];
        let solution = record.verified?;
        Some(crate::state::Incumbent {
            bound: crate::state::AcceptedBound {
                value: self.normalize(solution.quality.objective),
                source: record.source,
                trust: record.trust,
                claim_id: id,
            },
            solution,
        })
    }

    pub(super) fn report_candidate(&mut self, id: ClaimId, effects: &mut Vec<Effect>) {
        let claim = &self.ledger[&id].claim;
        if matches!(claim, Claim::DualBound { .. }) && reported(claim).is_none() {
            return self.reject(id, "invalid exact bound".into(), None, effects);
        }
        // Keep these out of LaneMath, including on retraction/rebuild.
        self.candidates.insert(id);
        let record = self.ledger.get_mut(&id).unwrap();
        record.disposition = ClaimDisposition::Accepted;
        record.detail =
            Some("Candidate recorded. No certified bound or conclusion changed.".into());
        effects.push(Effect::ClaimChanged {
            claim_id: id,
            disposition: ClaimDisposition::Accepted,
            verification_error: None,
        });
    }

    // Work in minimization units, then publish the threshold in original units.
    fn norm_decimal(&self, d: Decimal) -> Decimal {
        if self.config.objective_sense == ObjectiveSense::Maximize {
            -d
        } else {
            d
        }
    }

    fn threshold(&self, p: &Decimal) -> Decimal {
        p - decimal(self.config.relative_gap_limit) * p.abs()
    }

    // Display the quotient in binary64, but test the limit before division.
    pub(super) fn certified_gap(
        &self,
        primal: crate::state::Incumbent,
        id: ClaimId,
    ) -> (Gap, Option<crate::state::TerminationReason>) {
        use crate::state::TerminationReason::{GapLimit, Optimal};
        let Some(bound) = reported(&self.ledger[&id].claim) else {
            return (Gap::Unknown, None);
        };
        let d = self.norm_decimal(bound);
        let p = &self.witnesses[&primal.bound.claim_id].value;
        if self.strict_best().is_some_and(|(_, strict)| &d > strict) {
            return (
                Gap::Unknown,
                Some(crate::state::TerminationReason::Inconsistent),
            );
        }
        if &d >= p {
            let Claim::DualBound { value, .. } = self.ledger[&id].claim else {
                unreachable!()
            };
            if Self::above(self.normalize(value), primal.bound.value) {
                return (Gap::Unknown, None);
            }
            return (Gap::Finite(Finite::ZERO), Some(Optimal));
        }
        if p.is_zero() {
            return (Gap::Infinite, None);
        }
        let reason = (d >= self.threshold(p)).then_some(GapLimit);
        let gap = ((p - d) / p.abs())
            .to_f64()
            .and_then(|g| Finite::try_from(g).ok())
            .map_or(Gap::Infinite, Gap::Finite);
        (gap, reason)
    }

    pub(super) fn update_target(&mut self, effects: &mut Vec<Effect>) {
        if self.candidates.is_empty() && self.snapshot.proof_target.is_none() {
            return;
        }
        let incumbent = self.snapshot.effective.primal;
        let primal = incumbent.map(|p| self.witnesses[&p.bound.claim_id].value.clone());
        let strict = self.strict_best().map(|(_, d)| d.clone());
        let mut trigger = None;
        let threshold = primal.as_ref().map(|p| self.threshold(p));
        let mut contradicted = vec![];
        for &id in &self.candidates {
            let claim = &self.ledger[&id].claim;
            match claim {
                Claim::Infeasible { .. } if primal.is_some() => contradicted.push(id),
                Claim::Infeasible { .. } => {
                    trigger.get_or_insert(id);
                }
                Claim::DualBound { value, .. } => {
                    if let (Some(p), Some(t)) = (incumbent, &threshold) {
                        let d = self.norm_decimal(reported(claim).expect("validated report"));
                        if Self::above(self.normalize(*value), self.normalize(p.bound.value))
                            || strict.as_ref().is_some_and(|s| &d > s)
                        {
                            contradicted.push(id);
                        } else if d >= *t {
                            trigger.get_or_insert(id);
                        }
                    }
                }
                _ => {}
            }
        }
        for id in contradicted {
            let reason = "the reported claim excludes a checked feasible solution";
            self.revoke(id, reason, effects);
            effects.push(self.feedback(
                FeedbackKind::BoundConflict,
                reason.into(),
                vec![id],
                vec![id],
            ));
        }
        if let Some(target) = &self.snapshot.proof_target {
            // A better witness may refute the report but leave the *threshold* intact.
            let valid = match (&target.kind, &primal) {
                (ProofKind::Bound(f), Some(p)) => {
                    let d = self.norm_decimal(f.decimal.parse().unwrap());
                    strict.as_ref().is_none_or(|s| &d <= s) && d >= self.threshold(p)
                }
                (ProofKind::Infeasible, None) => true,
                _ => false,
            };
            if valid {
                return;
            }
            effects.push(Effect::ProofGoalInvalidated { id: target.id });
            self.snapshot.proof_target = None;
            for id in std::mem::take(&mut self.proofs).into_keys() {
                self.reject(id, "the proof goal was invalidated".into(), None, effects);
            }
        }
        let Some(trigger) = trigger else { return };
        let kind = match threshold {
            Some(t) => {
                let decimal = self.norm_decimal(t).normalized().to_plain_string();
                if decimal.len() > 1024 || !decimal.parse::<f64>().is_ok_and(f64::is_finite) {
                    return;
                }
                ProofKind::Bound(FormalBound {
                    decimal,
                    optimal: false,
                })
            }
            None => ProofKind::Infeasible,
        };
        let target = ProofTarget {
            id: ClaimId(self.snapshot.last_event.0),
            trigger,
            anchor: incumbent.map(|p| p.bound.claim_id),
            kind,
        };
        self.snapshot.proof_target = Some(target.clone());
        effects.push(Effect::ProofGoalIssued { target });
    }
}
