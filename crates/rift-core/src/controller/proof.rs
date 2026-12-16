use super::{Controller, ControllerError, Effect};
use crate::{
    ClaimId,
    bounds::{Finite, Gap},
    claim::TrustLevel,
    exact::{self, Q, normalize, threshold},
    proof::{Attempt, Basis, ExactValues, ProofGoal, ProofStatus, Receipt},
    state::{
        AcceptedBound, Incumbent, SessionPhase, Source, Termination, TerminationReason as Reason,
    },
};
use std::collections::{BTreeMap, BTreeSet};

/// Exact, minimization-normalized inputs shared by admission and adjudication.
#[derive(Clone, Debug, PartialEq)]
pub struct ProofWindow {
    primal: Q,
    strict: Option<Q>,
    required: Q,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Candidate {
    pub requested: Option<String>,
    pub primal: Finite,
    pub required: String,
    pub required_approx: Finite,
    pub conflict: bool,
    pub would_close: bool,
    pub goal_id: Option<u64>,
    pub meets_goal: Option<bool>,
}

impl ProofWindow {
    fn classify(&self, bound: &Q) -> Option<Reason> {
        if self.strict.as_ref().is_some_and(|s| bound > s) {
            return Some(Reason::Inconsistent);
        }
        if bound > &self.primal {
            let (d, p) = (exact::display(bound)?, exact::display(&self.primal)?);
            return Some(if Controller::above(d, p) {
                Reason::Inconsistent
            } else {
                Reason::Optimal
            });
        }
        if bound == &self.primal {
            Some(Reason::Optimal)
        } else if bound >= &self.required {
            Some(Reason::GapLimit)
        } else {
            None
        }
    }
}

impl crate::state::SolveSnapshot {
    /// A prediction for the requested bound itself, never a proof or a refutation.
    pub fn assess_proof(&self, requested: Option<&str>) -> Option<Candidate> {
        let window = self.proof_window.as_ref()?;
        let norm = |q| normalize(self.objective_sense, q);
        let goal = self.proof.goal.as_ref();
        let (fit, meets_goal) = match requested {
            Some(raw) => {
                let b = norm(exact::rational(raw)?);
                let meets = goal
                    .and_then(|g| g.requested.as_deref())
                    .and_then(exact::rational)
                    .map(|t| b >= norm(t));
                (window.classify(&b), meets)
            }
            None => (Some(Reason::Inconsistent), None),
        };
        let required = norm(window.required.clone());
        Some(Candidate {
            requested: requested.map(str::to_owned),
            primal: exact::display(&norm(window.primal.clone()))?,
            required_approx: exact::display(&required)?,
            required: required.to_string(),
            conflict: fit == Some(Reason::Inconsistent),
            would_close: matches!(fit, Some(Reason::Optimal | Reason::GapLimit)),
            goal_id: goal.map(|g| g.id),
            meets_goal,
        })
    }
}

#[derive(Default)]
pub(super) struct Gate {
    pub(super) numbers: BTreeMap<ClaimId, Q>,
    pub(super) witnesses: BTreeMap<ClaimId, ClaimId>,
    pub(super) strict: BTreeSet<ClaimId>,
    pub(super) live: bool,
    pub(super) independent: bool,
    pub(super) interrupted_check: bool,
    pub(super) policy_id: Option<crate::ArtifactId>,
    pub(super) eps: Q,
    next: u64,
    running: BTreeMap<String, (Attempt, ProofGoal)>,
    seen: BTreeSet<String>,
    best: Option<(Receipt, ProofGoal)>,
}

impl Gate {
    pub(super) fn new(limit: Finite) -> Self {
        Self {
            eps: exact::native(limit),
            ..Self::default()
        }
    }
}

impl Controller {
    pub fn set_gap_decimal(&mut self, text: &str) -> Result<(), ControllerError> {
        let eps = exact::decimal(text).ok_or(ControllerError::InvalidConfig)?;
        if self.snapshot.phase != SessionPhase::Preparing
            || eps < Q::default()
            || exact::display(&eps) != Some(self.config.relative_gap_limit)
        {
            return Err(ControllerError::InvalidConfig);
        }
        self.proof.eps = eps;
        Ok(())
    }

    pub fn set_proof_policy(
        &mut self,
        policy_id: crate::ArtifactId,
    ) -> Result<(), ControllerError> {
        if self.snapshot.phase != SessionPhase::Preparing || self.proof.policy_id.is_some() {
            return Err(ControllerError::InvalidConfig);
        }
        self.proof.policy_id = Some(policy_id);
        Ok(())
    }

    pub fn attempt_pending(&self, id: &str) -> bool {
        self.proof.running.contains_key(id)
    }

    // Direct attempts have their own immutable request. The event sequence
    // belongs to the controller and is returned in the admission ACK.
    pub(super) fn offer_proof(
        &mut self,
        id: String,
        snapshot: crate::ArtifactId,
        requested: Option<String>,
    ) {
        let seq = self.snapshot.last_event;
        if seq.0 <= self.proof.next
            || requested.as_deref().is_some_and(|s| {
                exact::rational(s)
                    .is_none_or(|q| q.to_string() != s || exact::display(&q).is_none())
            })
        {
            return;
        }
        let goal = ProofGoal {
            session_id: self.snapshot.session_id,
            model_id: self.config.model_id,
            policy_id: self.proof.policy_id,
            id: seq.0,
            issued_seq: seq,
            trigger: ClaimId(seq.0),
            anchor: None,
            requested,
        };
        if self.admit(
            Attempt {
                goal: seq.0,
                id,
                snapshot,
            },
            goal,
        ) {
            self.proof.next = seq.0;
        }
    }

    pub(super) fn submit_proof(&mut self, a: Attempt) {
        if let Some(g) = self.snapshot.proof.goal.as_ref().filter(|g| g.id == a.goal) {
            self.admit(a, g.clone());
        }
    }

    fn admit(&mut self, a: Attempt, goal: ProofGoal) -> bool {
        if self.snapshot.phase != SessionPhase::Running
            || self.stop.is_some()
            || !self.proof.seen.insert(a.id.clone())
        {
            return false;
        }
        self.proof.running.insert(a.id.clone(), (a, goal));
        true
    }

    pub(super) fn check_proof(&mut self, a: Attempt, receipt: Option<Receipt>) {
        if self
            .proof
            .running
            .get(&a.id)
            .is_none_or(|(attempt, _)| attempt != &a)
        {
            return;
        }
        let (_, goal) = self.proof.running.remove(&a.id).unwrap();
        if self.snapshot.phase != SessionPhase::Running || self.stop.is_some() {
            return;
        }
        let Some(receipt) = receipt.filter(|r| r.attempt == a && !r.receipt_id.is_empty()) else {
            return;
        };
        match (&goal.requested, &receipt.proved) {
            (None, None) => {}
            (Some(t), Some(b)) => {
                let Some(b) = exact::rational(b) else { return };
                if exact::display(&b).is_none() {
                    return;
                }
                let b = self.norm(b);
                if b < self.norm(exact::rational(t).unwrap())
                    || self
                        .proof
                        .best
                        .as_ref()
                        .is_some_and(|(old, _)| old.proved.is_none())
                    || self.proved().is_some_and(|old| old >= b)
                {
                    return;
                }
            }
            _ => return,
        }
        self.proof.best = Some((receipt, goal));
    }

    fn norm(&self, q: Q) -> Q {
        normalize(self.config.objective_sense, q)
    }
    fn proved(&self) -> Option<Q> {
        Some(self.norm(exact::rational(
            self.proof.best.as_ref()?.0.proved.as_ref()?,
        )?))
    }

    pub(super) fn certified_bound(&self) -> Option<(Q, ClaimId)> {
        let (_, goal) = self.proof.best.as_ref()?;
        Some((self.proved()?, ClaimId(goal.issued_seq.0)))
    }

    pub(super) fn proof_window(&self, id: ClaimId) -> ProofWindow {
        let primal = self.proof.numbers[&id].clone();
        ProofWindow {
            required: threshold(&primal, &self.proof.eps),
            primal,
            strict: self.strict_best().map(|i| self.proof.numbers[&i].clone()),
        }
    }

    pub(super) fn strict_best(&self) -> Option<ClaimId> {
        self.proof
            .strict
            .iter()
            .filter(|id| self.ledger[id].disposition == crate::claim::ClaimDisposition::Accepted)
            .min_by_key(|id| &self.proof.numbers[id])
            .copied()
    }

    pub(super) fn invalidate(&mut self, effects: &mut Vec<Effect>) {
        let Some(goal) = &self.snapshot.proof.goal else {
            return;
        };
        let Some(p) = self.strict_best() else {
            return;
        };
        if goal
            .requested
            .as_ref()
            .is_none_or(|t| self.norm(exact::rational(t).unwrap()) > self.proof.numbers[&p])
            && self
                .proof
                .best
                .as_ref()
                .is_none_or(|(_, g)| g.id != goal.id)
        {
            effects.push(Effect::ProofGoalInvalidated {
                goal: goal.id,
                witness: p,
            });
            self.proof
                .running
                .retain(|_, (attempt, _)| attempt.goal != goal.id);
            self.snapshot.proof.goal = None;
            self.snapshot.proof.requested = None;
        }
    }

    pub(super) fn issue(&mut self, primal: Option<Incumbent>, effects: &mut Vec<Effect>) {
        if self.snapshot.proof.goal.is_some() {
            return;
        }
        let (trigger, anchor, requested) = if let Some(p) = primal {
            let Some(d) = self.adaptive.dual else { return };
            let p = p.bound.claim_id;
            let t = threshold(&self.proof.numbers[&p], &self.proof.eps);
            if self.proof.numbers[&d.claim_id] < t {
                return;
            }
            (d.claim_id, Some(p), Some(self.norm(t).to_string()))
        } else if let Some(c) = self.adaptive.infeasible {
            (c.claim_id, None, None)
        } else {
            return;
        };
        self.proof.next += 1;
        let goal = ProofGoal {
            session_id: self.snapshot.session_id,
            policy_id: self.proof.policy_id,
            id: self.proof.next,
            model_id: self.config.model_id,
            issued_seq: self.snapshot.last_event,
            trigger,
            anchor,
            requested: requested.clone(),
        };
        self.snapshot.proof.status = ProofStatus::NotVerified;
        self.snapshot.proof.requested = requested;
        self.snapshot.proof.goal = Some(goal.clone());
        effects.push(Effect::ProofGoalIssued { goal });
    }

    pub(super) fn proof_busy(&self) -> bool {
        !self.proof.running.is_empty()
            || (self.proof.live && (self.proof.independent || self.snapshot.proof.goal.is_some()))
    }
    pub(super) fn proof_decision(&self, primal: Option<Incumbent>, at: u64) -> Option<Termination> {
        let (receipt, _) = self.proof.best.as_ref()?;
        let mut witness = primal.map(|p| p.bound.claim_id);
        let strict = self.strict_best();
        let proved = self.proved();
        if let Some(strict) = strict
            && proved
                .as_ref()
                .is_none_or(|b| *b > self.proof.numbers[&strict])
        {
            let mut term = Termination::new(Reason::Inconsistent, at)
                .supported_by(TrustLevel::VeriftAccepted, [strict]);
            term.receipt_id = Some(receipt.receipt_id.clone());
            term.detail =
                Some("VERIFT conclusion conflicts with an exact original-model witness".into());
            return Some(term);
        }
        let reason = match (witness, proved) {
            _ if self.baseline.unbounded.is_some() => Reason::Inconsistent,
            (None, None) => Reason::Infeasible,
            (Some(id), None) => {
                if self.proof.strict.contains(&id) {
                    Reason::Inconsistent
                } else {
                    return None;
                }
            }
            (Some(id), Some(b)) => {
                let reason = self.proof_window(id).classify(&b)?;
                if reason == Reason::Inconsistent {
                    // Exact contradictions were handled above. A large crossing
                    // with only a floating incumbent cannot support a decision.
                    return None;
                }
                if reason == Reason::Optimal {
                    // A floating assignment can displace a strict optimum
                    // even within its own lane. Prefer the exact artifact.
                    if !self.proof.strict.contains(&id)
                        && let Some(exact) = strict
                        && self.proof.numbers[&exact] == b
                    {
                        witness = Some(exact);
                    }
                }
                reason
            }
            _ => return None,
        };
        let mut term =
            Termination::new(reason, at).supported_by(TrustLevel::VeriftAccepted, witness);
        term.receipt_id = Some(receipt.receipt_id.clone());
        Some(term)
    }

    // The committed frame and serialized result share this projection. No candidate
    // or later cleanup event may replace the supporting dual.
    pub(super) fn freeze_result(&mut self, t: &Termination) {
        let mut frame = self.snapshot.effective;
        let mut corrected = false;
        let proof = &mut self.snapshot.proof;
        if t.basis == Basis::Verift {
            let (receipt, goal) = self
                .proof
                .best
                .as_ref()
                .expect("decision requires evidence");
            proof.goal = Some(goal.clone());
            proof.requested = goal.requested.clone();
            proof.evidence = Some(receipt.clone());
            if t.reason != Reason::Inconsistent {
                proof.status = ProofStatus::Verified
            }
        } else if t.basis == Basis::Baseline && t.reason != Reason::Inconsistent {
            proof.status = ProofStatus::NotRequired;
        } else {
            proof.status = ProofStatus::NotVerified;
        }
        if matches!(t.reason, Reason::Infeasible | Reason::Unbounded) {
            frame.primal = None
        }
        let pid = frame.primal.map(|p| p.bound.claim_id);
        let p = pid.map(|id| self.proof.numbers[&id].clone());
        let mut bits = None;
        let d = if matches!(
            t.reason,
            Reason::Infeasible | Reason::Unbounded | Reason::Inconsistent
        ) {
            frame.dual = None;
            None
        } else if t.basis == Basis::Verift {
            let d = self.proved().expect("finite receipt");
            frame.dual = Some(AcceptedBound {
                value: exact::display(&self.norm(d.clone())).unwrap(),
                trust: TrustLevel::VeriftAccepted,
                source: Source::Verift,
                claim_id: ClaimId(self.snapshot.proof.goal.as_ref().unwrap().issued_seq.0),
            });
            Some(d)
        } else {
            frame.dual = self.snapshot.baseline.dual;
            frame.dual.as_mut().map(|bound| {
                bits = Some(bound.value.get().to_bits());
                let d = self.proof.numbers[&bound.claim_id].clone();
                if let Some(p) = &p
                    && d > *p
                {
                    corrected = true;
                    bound.value = frame.primal.unwrap().bound.value;
                    return p.clone();
                }
                d
            })
        };
        frame.corrected_dual = corrected;
        // Keep both the recomputed primal and the certified rational intact.
        let gap = if t.basis == Basis::Verift && t.reason == Reason::Optimal {
            Some(Q::default())
        } else {
            p.as_ref()
                .zip(d.as_ref())
                .and_then(|(p, d)| exact::gap(p, d))
        };
        frame.gap = if p.is_some() && d.is_some() {
            gap.as_ref()
                .and_then(exact::display)
                .map_or(Gap::Infinite, Gap::Finite)
        } else {
            Gap::Unknown
        };
        self.snapshot.exact = ExactValues {
            primal: p.map(|v| self.norm(v).to_string()),
            dual: d.map(|v| self.norm(v).to_string()),
            gap: gap.map(|v| v.to_string()),
            relative_gap_limit: self.proof.eps.to_string(),
            strict_primal: pid.is_some_and(|id| self.proof.strict.contains(&id)),
            native_dual_bits: bits,
            witness: pid.is_some_and(|id| self.proof.witnesses.contains_key(&id)),
        };
        self.snapshot.effective = frame;
    }
}
