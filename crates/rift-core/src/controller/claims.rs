use super::{Controller, Effect, FeedbackKind, decision::LaneMath};
use crate::{
    ClaimId,
    claim::{Claim, ClaimDisposition, ClaimRecord, TrustLevel},
    event::Lane,
    miplib::{VerificationError, VerificationResult},
    state::{LaneStatus, SessionPhase, Termination, TerminationReason},
};

impl Controller {
    pub(super) fn receive_claim(
        &mut self,
        id: ClaimId,
        lane: Lane,
        claim: Claim,
        effects: &mut Vec<Effect>,
    ) {
        let lane_running = self.proof.witnesses.contains_key(&id)
            || (self.lane_state_mut(lane).status == LaneStatus::Running
                && (lane == Lane::Baseline || self.snapshot.adaptive_cutoff.is_none()));
        if let Claim::DualBound { value, .. } | Claim::Optimal { bound: value, .. } = claim {
            let q = self.proof.numbers.entry(id).or_insert_with(|| {
                crate::exact::normalize(self.config.objective_sense, crate::exact::native(value))
            });
            effects.push(Effect::BoundSubmitted {
                claim_id: id,
                lane,
                value: crate::exact::normalize(self.config.objective_sense, q.clone()).to_string(),
                bits: value.get().to_bits(),
            });
        }
        let trust = match lane {
            Lane::Baseline => TrustLevel::SolverReported,
            Lane::Adaptive => TrustLevel::AgentReported,
        };
        self.ledger.insert(
            id,
            ClaimRecord {
                id,
                source: lane,
                elapsed_ms: self.snapshot.elapsed_ms,
                claim: claim.clone(),
                trust,
                disposition: ClaimDisposition::Pending,
                verified: None,
                detail: None,
            },
        );
        if self.snapshot.phase != SessionPhase::Running || self.stop.is_some() || !lane_running {
            self.reject(
                id,
                "lane is no longer accepting claims".into(),
                None,
                effects,
            );
            return;
        }
        if let Some(target) = self.proof.witnesses.get(&id)
            && !self.ledger.get(target).is_some_and(|record| {
                record.source == Lane::Adaptive
                    && record.disposition == ClaimDisposition::Accepted
                    && matches!(
                        record.claim,
                        Claim::DualBound { .. } | Claim::Infeasible { .. }
                    )
            })
        {
            self.reject(
                id,
                "expected an active adaptive global bound or infeasibility report".into(),
                None,
                effects,
            );
            return;
        }
        match claim {
            Claim::PrimalSolution { solution } => {
                self.pending.insert(id, solution);
                effects.push(Effect::VerifySolution {
                    claim_id: id,
                    solution,
                });
            }
            Claim::Optimal { solution, .. } if lane == Lane::Baseline => {
                self.resolve_optimal(id, solution, effects);
            }
            Claim::Optimal { .. } => self.reject(
                id,
                "submit a solution and a dual bound; the controller determines optimality".into(),
                None,
                effects,
            ),
            Claim::DualBound { evidence: None, .. }
            | Claim::Infeasible { evidence: None }
            | Claim::Unbounded { evidence: None }
                if lane == Lane::Adaptive =>
            {
                self.reject(id, "adaptive claims require evidence".into(), None, effects);
            }
            Claim::Retract { claim_id } if lane == Lane::Adaptive => {
                self.retract(id, claim_id, effects);
            }
            Claim::Retract { .. } => self.reject(
                id,
                "the baseline channel cannot retract claims".into(),
                None,
                effects,
            ),
            _ => self.accept(id, effects),
        }
    }

    pub(super) fn receive_verification(
        &mut self,
        id: ClaimId,
        result: VerificationResult,
        effects: &mut Vec<Effect>,
    ) {
        if self.pending.remove(&id).is_none() {
            return;
        }
        let result = match result {
            VerificationResult::Checked {
                solution,
                exact_objective,
                strict,
            } => {
                if let Some(q) = crate::exact::rational(&exact_objective) {
                    self.proof
                        .numbers
                        .insert(id, crate::exact::normalize(self.config.objective_sense, q));
                    if strict {
                        self.proof.strict.insert(id);
                    }
                    VerificationResult::Accepted { solution }
                } else {
                    VerificationResult::Rejected {
                        error: VerificationError::Checker {
                            message: "invalid exact objective".into(),
                        },
                    }
                }
            }
            VerificationResult::Accepted { solution } => {
                self.proof.numbers.insert(
                    id,
                    crate::exact::native(self.normalize(solution.quality.objective)),
                );
                VerificationResult::Accepted { solution }
            }
            other => other,
        };
        match result {
            VerificationResult::Checked { .. } => unreachable!(),
            VerificationResult::Accepted { solution }
                if solution.model_id == self.config.model_id =>
            {
                let record = self.ledger.get_mut(&id).expect("pending claim in ledger");
                record.trust = TrustLevel::MiplibVerified;
                record.verified = Some(solution);
                self.accept(id, effects);
            }
            VerificationResult::Accepted { .. } => {
                self.reject(
                    id,
                    "solution was verified against a different model".into(),
                    None,
                    effects,
                );
            }
            VerificationResult::Rejected { error } => {
                self.reject(id, error.to_string(), Some(error), effects);
            }
        }
        self.resolve_dependents(id, effects);
    }

    fn resolve_dependents(&mut self, solution: ClaimId, effects: &mut Vec<Effect>) {
        if let Some(claims) = self.awaiting_solution.remove(&solution) {
            for id in claims {
                if self.ledger[&id].disposition == ClaimDisposition::Pending {
                    self.resolve_optimal(id, solution, effects);
                }
            }
        }
    }

    fn resolve_optimal(&mut self, id: ClaimId, solution: ClaimId, effects: &mut Vec<Effect>) {
        let record = &self.ledger[&id];
        let Claim::Optimal { bound, .. } = record.claim else {
            unreachable!("non-optimal claim in optimal verification");
        };
        let reference = self.ledger.get(&solution).filter(|candidate| {
            matches!(candidate.claim, Claim::PrimalSolution { .. })
                && candidate.source == Lane::Baseline
        });
        match reference {
            Some(candidate) if candidate.disposition == ClaimDisposition::Pending => {
                self.awaiting_solution.entry(solution).or_default().push(id);
            }
            Some(candidate) if candidate.disposition == ClaimDisposition::Accepted => {
                let objective = candidate
                    .verified
                    .expect("accepted primal verified")
                    .quality
                    .objective;
                let (primal, dual) = (self.normalize(objective), self.normalize(bound));
                if Self::above(primal, dual) {
                    self.reject(
                        id,
                        "reported optimal bound does not close the gap to the referenced solution"
                            .into(),
                        None,
                        effects,
                    );
                } else {
                    // An upper/lower crossing is handled with the same precedence
                    // as a standalone dual bound.
                    self.accept(id, effects);
                }
            }
            _ => self.reject(
                id,
                "optimal claim requires an accepted primal solution".into(),
                None,
                effects,
            ),
        }
    }

    fn retract(&mut self, id: ClaimId, target: ClaimId, effects: &mut Vec<Effect>) {
        let owned = self.ledger.get(&target).is_some_and(|record| {
            target != id
                && !self.proof.witnesses.contains_key(&target)
                && record.source == Lane::Adaptive
                && !matches!(record.claim, Claim::Retract { .. })
                && matches!(
                    record.disposition,
                    ClaimDisposition::Pending | ClaimDisposition::Accepted
                )
        });
        if !owned {
            self.reject(
                id,
                "only active claims from this lane can be retracted".into(),
                None,
                effects,
            );
            return;
        }
        self.revoke(target, "retracted by the adaptive lane", effects);
        self.rebuild_math();
        self.accept(id, effects);
    }

    fn accept(&mut self, id: ClaimId, effects: &mut Vec<Effect>) {
        let record = self.ledger.get_mut(&id).expect("known claim");
        record.disposition = ClaimDisposition::Accepted;
        match record.claim {
            Claim::PrimalSolution { .. } => self.snapshot.statistics.accepted_solutions += 1,
            Claim::DualBound { .. } | Claim::Optimal { .. } => {
                self.snapshot.statistics.accepted_dual_bounds += 1;
            }
            _ => {}
        }
        let math = match record.source {
            Lane::Baseline => &mut self.baseline,
            Lane::Adaptive => &mut self.adaptive,
        };
        math.accept(record, self.config.objective_sense, &self.proof);
        effects.push(change(id, ClaimDisposition::Accepted));
    }

    fn reject(
        &mut self,
        id: ClaimId,
        detail: String,
        verification_error: Option<VerificationError>,
        effects: &mut Vec<Effect>,
    ) {
        let record = self.ledger.get_mut(&id).expect("known claim");
        record.disposition = ClaimDisposition::Rejected;
        record.detail = Some(detail.clone());
        if record.source == Lane::Adaptive
            && !self.proof.witnesses.contains_key(&id)
            && self.snapshot.phase == SessionPhase::Running
            && self.stop.is_none()
        {
            effects.push(self.feedback(FeedbackKind::RejectedClaim, detail, vec![id], Vec::new()));
        }
        effects.push(Effect::ClaimChanged {
            claim_id: id,
            disposition: ClaimDisposition::Rejected,
            verification_error,
        });
    }

    pub(super) fn revoke(&mut self, id: ClaimId, detail: &str, effects: &mut Vec<Effect>) {
        let record = self.ledger.get_mut(&id).expect("known claim");
        record.disposition = ClaimDisposition::Revoked;
        record.detail = Some(detail.into());
        self.pending.remove(&id);
        self.snapshot.statistics.revoked_claims += 1;
        effects.push(change(id, ClaimDisposition::Revoked));
    }

    pub(super) fn rebuild_math(&mut self) {
        self.baseline = LaneMath::default();
        self.adaptive = LaneMath::default();
        for record in self
            .ledger
            .values()
            .filter(|r| r.disposition == ClaimDisposition::Accepted)
        {
            let math = match record.source {
                Lane::Baseline => &mut self.baseline,
                Lane::Adaptive => &mut self.adaptive,
            };
            math.accept(record, self.config.objective_sense, &self.proof);
        }
    }

    pub(super) fn stop(
        &mut self,
        reason: TerminationReason,
        elapsed_ms: u64,
        detail: Option<String>,
        effects: &mut Vec<Effect>,
    ) {
        if self.snapshot.phase != SessionPhase::Running || self.stop.is_some() {
            return;
        }
        let mut termination = Termination::new(reason, elapsed_ms);
        termination.detail = detail;
        self.proof.interrupted_check = !self.pending.is_empty();
        self.stop = Some(termination);
        for (id, _) in std::mem::take(&mut self.pending) {
            self.reject(
                id,
                "verification did not finish within the active solve".into(),
                None,
                effects,
            );
            self.resolve_dependents(id, effects);
        }
    }
}

fn change(claim_id: ClaimId, disposition: ClaimDisposition) -> Effect {
    Effect::ClaimChanged {
        claim_id,
        disposition,
        verification_error: None,
    }
}
