use super::{Controller, Effect};
use crate::{
    ArtifactId, ClaimId,
    bounds::Finite,
    claim::{ClaimDisposition, TrustLevel},
    proof::{ProofBinding, ProofClaimKind, ProofMode, ProofResult, ProofSemantics, ProofStatus},
    state::SessionPhase,
};

impl Controller {
    pub(super) fn request_proof(
        &mut self,
        claim_id: ClaimId,
        value: Finite,
        evidence: ArtifactId,
        effects: &mut Vec<Effect>,
    ) {
        let session_id = self.snapshot.session_id;
        let binding = ProofBinding {
            task_id: ProofBinding::task_id(session_id, claim_id),
            session_id,
            claim_id,
            model_hash: self.config.model_id,
            claim_kind: ProofClaimKind::DualBound,
            canonical_bound: self.normalize(value),
            objective_sense: self.config.objective_sense,
            semantics: ProofSemantics::ExactMps,
            deadline: self
                .snapshot
                .elapsed_ms
                .saturating_add(self.proof_time_limit_ms)
                .min(self.config.time_limit_ms),
        };
        self.ledger
            .get_mut(&claim_id)
            .expect("known claim")
            .proof_status = Some(ProofStatus::Pending);
        self.pending_proofs.insert(claim_id, binding);
        effects.push(Effect::CreateProofTask { binding, evidence });
    }

    pub(super) fn receive_proof(&mut self, result: ProofResult, effects: &mut Vec<Effect>) {
        use ProofStatus as Status;
        let id = result.binding.claim_id;
        if self.snapshot.phase != SessionPhase::Running
            || self.stop.is_some()
            || self.pending_proofs.get(&id) != Some(&result.binding)
            || result.status == Status::Pending
        {
            return;
        }
        self.pending_proofs.remove(&id);
        let mut status = result.status;
        let mut detail = result.detail;
        if matches!(status, Status::Verified | Status::Disproved) {
            if result.proof_hash.is_none() || result.target_hash.is_none() {
                status = Status::Error;
                detail = Some("proof result is missing its archived hashes".into());
            } else if self.snapshot.elapsed_ms >= result.binding.deadline {
                status = Status::Unknown;
                detail = Some("proof result arrived after its task deadline".into());
            }
        }
        let record = self.ledger.get_mut(&id).expect("known proof claim");
        record.proof_status = Some(status);
        effects.push(Effect::ProofStatusChanged {
            claim_id: id,
            status,
        });
        if self.proof_mode != ProofMode::Strict {
            return;
        }
        if status == Status::Verified && record.disposition == ClaimDisposition::Pending {
            record.trust = TrustLevel::LeanVerified;
            self.accept(id, effects);
        } else if record.disposition == ClaimDisposition::Pending {
            let detail = detail.unwrap_or_else(|| match status {
                Status::Disproved => "Lean verified a feasible counterexample to the bound".into(),
                _ => "the Adaptive bound did not receive a valid Lean proof".into(),
            });
            self.reject(id, detail, None, effects);
        }
    }

    pub(super) fn cancel_proof(&mut self, id: ClaimId, detail: &str, effects: &mut Vec<Effect>) {
        if let Some(binding) = self.pending_proofs.remove(&id) {
            self.ledger
                .get_mut(&id)
                .expect("known proof claim")
                .proof_status = Some(ProofStatus::Cancelled);
            effects.push(Effect::CancelProofTask {
                binding,
                detail: detail.to_owned(),
            });
            effects.push(Effect::ProofStatusChanged {
                claim_id: id,
                status: ProofStatus::Cancelled,
            });
        }
    }

    pub(super) fn cancel_proofs(&mut self, detail: &str, effects: &mut Vec<Effect>) {
        let ids: Vec<_> = self.pending_proofs.keys().copied().collect();
        for id in ids {
            self.cancel_proof(id, detail, effects);
            if self.proof_mode == ProofMode::Strict
                && self.ledger[&id].disposition == ClaimDisposition::Pending
            {
                self.reject(id, detail.into(), None, effects);
            }
        }
    }
}
