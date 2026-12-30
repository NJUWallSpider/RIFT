//! The data contains only the typed inputs to the in-memory controller and
//! rounded node readings from HiGHS. No prompts, paths, sessions or MPS data.
//! Never execute effects, load a user journal or write an artifact from here.
use super::{App, Feeds, Info};
use crate::tui::app::Point;
use anyhow::{Context, Result, ensure};
use rift_core::{
    SessionId,
    bounds::ObjectiveSense,
    controller::Controller,
    event::Event,
    miplib::VerificationResult,
    state::{ControllerConfig, SolveSnapshot},
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Sample {
    elapsed_ms: u64,
    #[serde(flatten)]
    event: Event,
}

struct Step {
    snapshot: SolveSnapshot,
    line: Vec<u8>,
}

pub(super) struct Recording {
    steps: Vec<Step>,
    points: Vec<Point>,
    nodes: Vec<(u64, &'static str)>,
    seen: usize,
    readings: usize,
}

impl Recording {
    pub fn load(info: &Info) -> Result<Self> {
        let samples: Vec<Sample> = include_str!("markshare2.jsonl")
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;
        let model_id = samples
            .iter()
            .find_map(|s| match &s.event {
                Event::SolutionVerified {
                    result: VerificationResult::Accepted { solution },
                    ..
                } => Some(solution.model_id),
                _ => None,
            })
            .context("missing demo model")?;
        let mut controller = Controller::new(
            SessionId(uuid::Uuid::nil()),
            ControllerConfig {
                no_baseline: false,
                no_verify: false,
                model_id,
                objective_sense: ObjectiveSense::Minimize,
                relative_gap_limit: info.gap_limit.try_into()?,
                time_limit_ms: info.time_limit_ms,
            },
        )?;
        let mut points = Vec::with_capacity(samples.len());
        let mut steps = Vec::with_capacity(samples.len());
        for sample in samples {
            let envelope = controller.envelope(sample.event, sample.elapsed_ms);
            let mut line = serde_json::to_value(&envelope)?;
            let mut effects = controller.apply(envelope)?;
            // Internal instructions generated for a live agent do not belong in a replay.
            effects.retain(|e| !matches!(e, rift_core::controller::Effect::NotifyAdaptive { .. }));
            line["effects"] = serde_json::to_value(effects)?;
            points.push(Point::from(controller.snapshot()));
            steps.push(Step {
                snapshot: controller.snapshot().clone(),
                line: serde_json::to_vec(&line)?,
            });
        }
        ensure!(
            steps.first().is_some_and(|s| s.snapshot.elapsed_ms == 0),
            "missing first replay frame"
        );
        let nodes = include_str!("nodes.csv")
            .lines()
            .map(|row| {
                let (ms, count) = row.split_once(',').context("node reading")?;
                Ok((ms.parse()?, count))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            steps,
            points,
            nodes,
            seen: 0,
            readings: 0,
        })
    }

    pub fn seek(&mut self, app: &mut App, ms: u64) -> (&SolveSnapshot, &[Point]) {
        let end = self.steps.partition_point(|s| s.snapshot.elapsed_ms <= ms);
        let count = self.nodes.partition_point(|(t, _)| *t <= ms);
        if end < self.seen || count < self.readings {
            app.feeds = Feeds::new(app.lang, None);
            app.scroll = 0;
            app.follow = true;
            self.seen = 0;
            self.readings = 0;
        }
        for s in &self.steps[self.seen..end] {
            app.feeds.timeline.push_line(&s.line);
        }
        for &(t, nodes) in &self.nodes[self.readings..count] {
            app.feeds.baseline.0.push_back(format!(
                "{:>6.1} s     HiGHS    {nodes:>8}  {}",
                t as f64 / 1000.0,
                app.lang.pick("nodes", "个节点")
            ));
        }
        app.nodes = self.nodes[..count].last().map(|(_, n)| (*n).to_owned());
        self.readings = count;
        self.seen = end;
        (&self.steps[end - 1].snapshot, &self.points[..end])
    }
}
