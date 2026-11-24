//! Running bots against a world with detectors.

use std::time::Instant;

use euc_verify::{FindingDraft, FindingKind};

use crate::{BotSettings, BotWorld, Detector, PlaytestBot};

/// One bot driving one player.
struct Seat {
    player: u8,
    bot: Box<dyn PlaytestBot>,
}

/// Steps a [`BotWorld`] with bots and runs detectors over every player each tick.
pub struct BotRun<W: BotWorld> {
    world: W,
    seats: Vec<Seat>,
    /// Detectors per player, made by the factory given to [`BotRun::new`].
    detectors: Vec<(u8, Vec<Box<dyn Detector>>)>,
    seed: u64,
}

/// What a run found.
#[derive(Clone, Debug, Default)]
pub struct BotReport {
    pub ticks: u64,
    /// Findings in the order the detectors raised them.
    pub findings: Vec<FindingDraft>,
    /// Each bot's player, kind and coverage, for bots scored on it.
    pub coverage: Vec<(u8, &'static str, Option<f64>)>,
    /// Slowest `act`, in microseconds.
    pub act_us_max: f64,
    /// `act` calls over `verify.bot_act_budget_us`.
    pub act_over_budget: u32,
    pub snapshots: u32,
    pub restores: u32,
}

impl BotReport {
    /// A finding for each bot whose coverage is under `verify.explorer_coverage_min`.
    pub fn coverage_findings(&self, settings: &BotSettings, map: &str) -> Vec<FindingDraft> {
        self.coverage
            .iter()
            .filter_map(|&(player, kind, coverage)| {
                let coverage = coverage?;
                (coverage < settings.explorer_coverage_min).then(|| {
                    FindingDraft::new(
                        FindingKind::ScenarioAssertion,
                        format!(
                            "the {kind} bot for player {player} covered {:.1} % of {map}, under the {:.1} % floor",
                            coverage * 100.0,
                            settings.explorer_coverage_min * 100.0
                        ),
                        vec!["coverage".into(), map.into(), kind.into()],
                    )
                })
            })
            .collect()
    }
}

impl<W: BotWorld> BotRun<W> {
    /// A run over `world`; `detectors` makes each player's detectors.
    pub fn new(world: W, seed: u64, detectors: impl Fn() -> Vec<Box<dyn Detector>>) -> Self {
        let detectors = world
            .players()
            .into_iter()
            .map(|p| (p, detectors()))
            .collect();
        Self {
            world,
            seats: Vec::new(),
            detectors,
            seed,
        }
    }

    /// Seats `bot` at `player`, reset with the run's seed and the world's setup.
    pub fn with_bot(mut self, player: u8, mut bot: Box<dyn PlaytestBot>) -> Self {
        bot.reset(
            self.seed ^ u64::from(player).wrapping_mul(0x9e37_79b9_7f4a_7c15),
            &self.world.setup(),
        );
        self.seats.push(Seat { player, bot });
        self
    }

    pub fn world(&self) -> &W {
        &self.world
    }

    pub fn into_world(self) -> W {
        self.world
    }

    /// The bot at `player`, to read its own state after a run.
    pub fn bot(&self, player: u8) -> Option<&dyn PlaytestBot> {
        self.seats
            .iter()
            .find(|seat| seat.player == player)
            .map(|seat| seat.bot.as_ref())
    }

    /// Runs `ticks` ticks, or until the world fails a step. A run seats at most one bot that
    /// restores: a restore rewinds every player.
    pub fn run(&mut self, ticks: u64, settings: &BotSettings) -> Result<BotReport, String> {
        let restoring = self.seats.iter().filter(|s| s.bot.restores()).count();
        if restoring > 1 {
            return Err(format!(
                "{restoring} seated bots restore snapshots; a restore rewinds every player, so seat one"
            ));
        }
        let first = self.detectors.first().map(|(player, _)| *player);
        let mut report = BotReport::default();
        let budget_us = settings.bot_act_budget_us as f64;
        for _ in 0..ticks {
            let tick = self.world.tick();
            let mut frames = Vec::with_capacity(self.seats.len());
            for seat in &mut self.seats {
                let obs = self.world.observe(seat.player);
                // Wall time only measures the bot against its budget; it never steers play.
                #[allow(clippy::disallowed_methods)]
                let started = Instant::now();
                let frame = seat.bot.act(&obs, tick);
                // The same wall-time measurement.
                #[allow(clippy::disallowed_methods)]
                let us = started.elapsed().as_secs_f64() * 1e6;
                report.act_us_max = report.act_us_max.max(us);
                report.act_over_budget += u32::from(us > budget_us);
                frames.push((seat.player, frame));
                if seat.bot.wants_snapshot()
                    && let Some(id) = self.world.snapshot()
                {
                    seat.bot.snapshot_taken(id);
                    report.snapshots += 1;
                }
            }
            self.world.step(&frames)?;
            report.ticks += 1;
            for (player, detectors) in &mut self.detectors {
                let view = self.world.detector_view(*player);
                for detector in detectors.iter_mut() {
                    if detector.per_world() && Some(*player) != first {
                        continue;
                    }
                    if let Some(finding) = detector.observe(&view, tick) {
                        report.findings.push(finding);
                    }
                }
            }
            for seat in &mut self.seats {
                if let Some(id) = seat.bot.wants_restore() {
                    if !self.world.restore(id) {
                        seat.bot.restore_failed(id);
                        continue;
                    }
                    report.restores += 1;
                    for (_, detectors) in &mut self.detectors {
                        detectors.iter_mut().for_each(|d| d.reset());
                    }
                }
            }
        }
        report.coverage = self
            .seats
            .iter()
            .map(|seat| (seat.player, seat.bot.kind(), seat.bot.coverage()))
            .collect();
        Ok(report)
    }
}
