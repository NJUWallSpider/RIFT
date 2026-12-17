use super::{
    Controller, Effect, FeedbackKind, ProofGoal, ProofKind, ProofPath, ProofReceipt,
    decision::LaneMath,
};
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
        // Resolve at event admission, after any intervening refutation.
        let claim = match claim {
            Claim::Proof { target, evidence } if lane == Lane::Adaptive => self
                .snapshot
                .proof_target
                .as_ref()
                .filter(|t| t.id == target)
                .map(|t| t.submission(evidence))
                .unwrap_or(claim),
            _ => claim,
        };
        let lane_running = self.lane_state_mut(lane).status == LaneStatus::Running;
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
                self.report_candidate(id, effects);
            }
            Claim::Proof { .. } => {
                self.reject(id, "no matching active proof goal".into(), None, effects)
            }
            Claim::DualBound {
                evidence: Some(evidence),
                ..
            }
            | Claim::Infeasible {
                evidence: Some(evidence),
            }
            | Claim::Unbounded {
                evidence: Some(evidence),
            } if lane == Lane::Adaptive => {
                let kind = match claim {
                    Claim::DualBound { value, formal, .. } => {
                        let request = formal.unwrap_or_else(|| crate::claim::FormalBound {
                            decimal: value.get().to_string(),
                            optimal: false,
                        });
                        if request.decimal.len() > 1024
                            || request.decimal.parse::<f64>().ok() != Some(value.get())
                        {
                            self.reject(id, "decimal bound mismatch".into(), None, effects);
                            return;
                        }
                        ProofKind::Bound(request)
                    }
                    Claim::Infeasible { .. } => ProofKind::Infeasible,
                    Claim::Unbounded { .. } => ProofKind::Unbounded,
                    _ => unreachable!(),
                };
                let goal = ProofGoal {
                    claim_id: id,
                    model: self.config.model_id,
                    sense: self.config.objective_sense,
                    kind,
                    evidence,
                };
                self.proofs.insert(id, goal.clone());
                effects.push(Effect::VerifyProof { goal });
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

    pub(super) fn receive_proof(
        &mut self,
        goal: ProofGoal,
        result: Result<ProofReceipt, String>,
        effects: &mut Vec<Effect>,
    ) {
        let id = goal.claim_id;
        if self.proofs.remove(&id).is_none() {
            return;
        }
        match result {
            Ok(receipt) => {
                let record = self.ledger.get_mut(&id).expect("pending proof");
                record.trust = match receipt.path {
                    ProofPath::Kernel => TrustLevel::Kernel,
                    ProofPath::Native => TrustLevel::Native,
                    ProofPath::Solver => TrustLevel::Solver,
                };
                record.detail = Some(receipt.detail);
                self.accept(id, effects);
            }
            Err(message) => self.reject(id, message, None, effects),
        }
    }

    pub(super) fn cancel_proofs(&mut self, effects: &mut Vec<Effect>) {
        for id in std::mem::take(&mut self.proofs).into_keys() {
            self.reject(
                id,
                "solve ended before proof replay finished".into(),
                None,
                effects,
            );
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
        match result {
            VerificationResult::Accepted {
                solution,
                exact_objective,
                strict,
            } if solution.model_id == self.config.model_id => {
                let Some(witness) = self.witness(
                    solution.quality.objective,
                    exact_objective.as_deref(),
                    strict,
                ) else {
                    self.reject(id, "invalid exact checker objective".into(), None, effects);
                    self.resolve_dependents(id, effects);
                    return;
                };
                self.witnesses.insert(id, witness);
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
        math.accept(record, self.config.objective_sense);
        effects.push(change(id, ClaimDisposition::Accepted));
    }

    pub(super) fn reject(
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
        self.candidates.remove(&id);
        self.witnesses.remove(&id);
        self.pending.remove(&id);
        self.proofs.remove(&id);
        self.snapshot.statistics.revoked_claims += 1;
        effects.push(change(id, ClaimDisposition::Revoked));
    }

    pub(super) fn rebuild_math(&mut self) {
        self.baseline = LaneMath::default();
        self.adaptive = LaneMath::default();
        for record in self.ledger.values().filter(|r| {
            r.disposition == ClaimDisposition::Accepted && !self.candidates.contains(&r.id)
        }) {
            let math = match record.source {
                Lane::Baseline => &mut self.baseline,
                Lane::Adaptive => &mut self.adaptive,
            };
            math.accept(record, self.config.objective_sense);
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
        self.stop = Some(termination);
        self.cancel_proofs(effects);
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
