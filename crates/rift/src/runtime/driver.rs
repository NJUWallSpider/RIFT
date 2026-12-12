use super::verification::Verifier;
use crate::{journal::Journal, proof::service::Service as ProofService, tui::History};
use anyhow::{Context, Result, bail};
use rift_core::{
    ClaimId,
    claim::{Claim, ClaimDisposition, TrustLevel},
    controller::{AdaptiveFeedback, Controller, Effect},
    event::{AgentKind, Event, Lane, TokenUsage},
    miplib::VerificationError,
    proof::ProofStatus,
    state::{SessionPhase, SolveSnapshot},
};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub struct Clock {
    start: Instant,
    deadline: Instant,
}

impl Clock {
    pub(super) fn start(limit: Duration) -> Self {
        let start = Instant::now();
        // The controller uses whole milliseconds for event timestamps; share its cutoff.
        let deadline = start + Duration::from_millis(limit.as_millis() as u64);
        Self { start, deadline }
    }

    pub fn elapsed(self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    pub fn start_time(self) -> Instant {
        self.start
    }

    pub fn remaining(self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    pub fn expired(self) -> bool {
        Instant::now() >= self.deadline
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Admission {
    Open,
    Reviewing,
    Closed,
}

pub(super) struct Arrival {
    elapsed: u64,
    event: Event,
    respond: Option<oneshot::Sender<ClaimReceipt>>,
}

#[derive(Clone)]
pub struct EventSink {
    sender: mpsc::Sender<Arrival>,
    admission: watch::Sender<Admission>,
    pub clock: Clock,
}

pub struct ClaimReceipt {
    pub id: ClaimId,
    pub disposition: ClaimDisposition,
    pub trust: TrustLevel,
    pub detail: Option<String>,
    pub verification_error: Option<VerificationError>,
    pub proof_status: Option<ProofStatus>,
}

pub struct ObserverSink(pub(super) EventSink);

impl ObserverSink {
    pub async fn started(&self) -> Result<()> {
        self.0.event(Event::ObserverStarted).await
    }

    pub async fn model(&self, model: String) -> Result<()> {
        self.0.event(Event::ObserverModelSelected { model }).await
    }

    pub async fn tokens(&self, usage: TokenUsage) -> Result<()> {
        self.0
            .event(Event::TokenUsageUpdated {
                agent: AgentKind::Observer,
                usage,
            })
            .await
    }

    pub async fn report(&self, text: String, source: &str) -> Result<()> {
        self.0
            .event(Event::ObserverReport {
                text,
                source: source.into(),
            })
            .await
    }
}

impl EventSink {
    pub(super) fn channel(clock: Clock, capacity: usize) -> (Self, mpsc::Receiver<Arrival>) {
        let (sender, inbox) = mpsc::channel(capacity);
        let (admission, _) = watch::channel(Admission::Open);
        (
            Self {
                sender,
                admission,
                clock,
            },
            inbox,
        )
    }

    pub(super) fn close_claims(&self) {
        self.admission.send_replace(Admission::Closed);
    }

    pub async fn event(&self, event: Event) -> Result<()> {
        self.enqueue(event, None).await
    }

    pub async fn submit(&self, lane: Lane, claim: Claim) -> Result<()> {
        self.event(Event::ClaimReceived { lane, claim }).await
    }

    pub async fn claim(&self, lane: Lane, claim: Claim) -> Result<oneshot::Receiver<ClaimReceipt>> {
        let (send, receive) = oneshot::channel();
        self.enqueue(Event::ClaimReceived { lane, claim }, Some(send))
            .await?;
        Ok(receive)
    }

    async fn enqueue(
        &self,
        event: Event,
        respond: Option<oneshot::Sender<ClaimReceipt>>,
    ) -> Result<()> {
        if !matches!(event, Event::ClaimReceived { .. }) {
            let permit = self.sender.reserve().await.context("controller stopped")?;
            permit.send(Arrival {
                elapsed: self.clock.elapsed(),
                event,
                respond,
            });
            return Ok(());
        }
        let mut admission = self.admission.subscribe();
        loop {
            admission
                .wait_for(|state| *state != Admission::Reviewing)
                .await?;
            let permit = self.sender.reserve().await.context("controller stopped")?;
            // Holding a watch read lock across the synchronous send makes the
            // transition to Reviewing a barrier for previously admitted claims.
            let state = self.admission.borrow();
            match *state {
                Admission::Open => {
                    permit.send(Arrival {
                        elapsed: self.clock.elapsed(),
                        event,
                        respond,
                    });
                    return Ok(());
                }
                Admission::Closed => bail!("session is finalizing"),
                Admission::Reviewing => {}
            }
        }
    }
}

pub(super) struct Running {
    pub(super) controller: Controller,
    pub(super) journal: Journal,
    sink: EventSink,
    snapshots: watch::Sender<SolveSnapshot>,
    feedback: watch::Sender<Option<AdaptiveFeedback>>,
    history: Option<Arc<History>>,
    verifier: Verifier,
    proof: Option<ProofService>,
    replies: HashMap<ClaimId, oneshot::Sender<ClaimReceipt>>,
}

impl Running {
    pub(super) fn new(
        controller: Controller,
        journal: Journal,
        sink: EventSink,
        snapshots: watch::Sender<SolveSnapshot>,
        feedback: watch::Sender<Option<AdaptiveFeedback>>,
        history: Option<Arc<History>>,
        verifier: Verifier,
    ) -> Self {
        Self {
            controller,
            journal,
            sink,
            snapshots,
            feedback,
            history,
            verifier,
            proof: None,
            replies: HashMap::new(),
        }
    }

    pub(super) fn set_proof(&mut self, proof: ProofService) {
        self.proof = Some(proof);
    }

    pub(super) async fn drive(
        &mut self,
        inbox: &mut mpsc::Receiver<Arrival>,
        cancel: CancellationToken,
    ) -> Result<()> {
        let deadline = tokio::time::sleep_until(self.sink.clock.deadline.into());
        tokio::pin!(deadline);
        let mut deadline_seen = false;
        let mut cancel_seen = false;
        let mut review = None::<usize>;
        loop {
            if self.controller.snapshot().provisional.is_some() {
                let remaining = review.get_or_insert_with(|| {
                    self.sink.admission.send_replace(Admission::Reviewing);
                    inbox.len()
                });
                if *remaining == 0 && self.controller.can_commit() {
                    self.apply(Event::CommitDecision, self.sink.clock.elapsed(), None)
                        .await?;
                    if self.controller.snapshot().phase == SessionPhase::Finalizing {
                        return Ok(());
                    }
                }
            } else if review == Some(0) {
                self.sink.admission.send_replace(Admission::Open);
                review = None;
            }
            tokio::select! {
                biased;
                Some(arrival) = inbox.recv() => {
                    if let Some(remaining) = &mut review {
                        *remaining = remaining.saturating_sub(1);
                    }
                    self.arrived(arrival).await?;
                }
                _ = &mut deadline, if !deadline_seen => {
                    deadline_seen = true;
                    self.verifier.cancel.cancel();
                    self.apply(Event::DeadlineReached, self.sink.clock.elapsed(), None).await?;
                }
                _ = cancel.cancelled(), if !cancel_seen => {
                    cancel_seen = true;
                    self.verifier.cancel.cancel();
                    self.apply(Event::CancellationRequested, self.sink.clock.elapsed(), None).await?;
                }
            }
        }
    }

    pub(super) async fn drain(
        &mut self,
        inbox: &mut mpsc::Receiver<Arrival>,
        tasks: &mut JoinSet<()>,
    ) -> Result<()> {
        while !tasks.is_empty() || !self.verifier.tasks.is_empty() {
            tokio::select! {
                Some(arrival) = inbox.recv() => self.arrived(arrival).await?,
                _ = tasks.join_next(), if !tasks.is_empty() => {},
                _ = self.verifier.tasks.join_next(), if !self.verifier.tasks.is_empty() => {},
            }
        }
        while let Ok(arrival) = inbox.try_recv() {
            self.arrived(arrival).await?;
        }
        Ok(())
    }

    async fn arrived(&mut self, arrival: Arrival) -> Result<()> {
        self.apply(arrival.event, arrival.elapsed, arrival.respond)
            .await
    }

    pub(super) async fn apply(
        &mut self,
        event: Event,
        elapsed: u64,
        respond: Option<oneshot::Sender<ClaimReceipt>>,
    ) -> Result<()> {
        let mut follow = self.apply_one(event, elapsed, respond).await?;
        while let Some(event) = follow {
            follow = self
                .apply_one(event, self.sink.clock.elapsed(), None)
                .await?;
        }
        Ok(())
    }

    async fn apply_one(
        &mut self,
        event: Event,
        elapsed: u64,
        respond: Option<oneshot::Sender<ClaimReceipt>>,
    ) -> Result<Option<Event>> {
        if let Event::ProofFinished { result } = &event
            && let Some(proof) = &mut self.proof
        {
            proof.finished(result.binding);
        }
        let envelope = self.controller.envelope(event, elapsed);
        let id = ClaimId(envelope.id.0);
        let effects = self.controller.apply(envelope.clone())?;
        self.journal
            .append(envelope, &effects, &self.controller)
            .await?;
        if let Some(history) = &self.history {
            history.record(self.controller.snapshot());
        }
        self.snapshots
            .send_replace(self.controller.snapshot().clone());
        if let Some(reply) = respond {
            self.replies.insert(id, reply);
        }
        while let Some(joined) = self.verifier.tasks.try_join_next() {
            joined.context("verification task failed")?;
        }
        let mut follow = None;
        for effect in effects {
            match effect {
                Effect::NotifyAdaptive { feedback } => {
                    self.feedback.send_replace(Some(feedback));
                }
                Effect::VerifySolution { claim_id, solution } => {
                    self.verifier.start(claim_id, solution, self.sink.clone());
                }
                Effect::CreateProofTask { binding, evidence } => {
                    let service = self
                        .proof
                        .as_mut()
                        .context("proof service is unavailable")?;
                    follow = service.submit(binding, evidence, self.sink.clock.start_time());
                    // A strict claim is pending while Adaptive continues solving.
                    self.reply(binding.claim_id, None)?;
                }
                Effect::CancelProofTask { binding, .. } => {
                    if let Some(proof) = &mut self.proof {
                        proof.cancel(binding.task_id);
                    }
                }
                Effect::ClaimChanged {
                    claim_id,
                    verification_error,
                    ..
                } => {
                    self.reply(claim_id, verification_error)?;
                }
                _ => {}
            }
        }
        Ok(follow)
    }

    fn reply(
        &mut self,
        claim_id: ClaimId,
        verification_error: Option<VerificationError>,
    ) -> Result<()> {
        if let Some(reply) = self.replies.remove(&claim_id) {
            let record = self
                .controller
                .claim(claim_id)
                .context("claim response ledger entry")?;
            let _ = reply.send(ClaimReceipt {
                id: claim_id,
                disposition: record.disposition,
                trust: record.trust,
                detail: record.detail.clone(),
                proof_status: record.proof_status,
                verification_error,
            });
        }
        Ok(())
    }
}
