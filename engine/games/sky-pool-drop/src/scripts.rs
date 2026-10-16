//! The game's visual-script graphs and the host API they call: the gust schedule
//! (`wind.mgraph`), the tier gates (`tier-gates.mgraph`) and the landing call
//! (`landing-call.mgraph`), all run through `mer_script` on the fixed tick.

use mer_math::{Rng, StreamId};
use mer_script::{
    ApiVersion, GraphCompiler, HostBindings, PinType, ScriptError, ScriptGraph, ScriptHost,
    ScriptModuleId, TickEnv, Value,
};
use mer_weather::WindField;

use crate::round::Round;

pub const API_VERSION: ApiVersion = ApiVersion::new(1, 0);
pub const WIND_GRAPH: &str = include_str!("../content/scripts/wind.mgraph");
pub const TIER_GATES_GRAPH: &str = include_str!("../content/scripts/tier-gates.mgraph");
pub const LANDING_CALL_GRAPH: &str = include_str!("../content/scripts/landing-call.mgraph");

/// Custom events the game raises.
pub const ROUND_START: &str = "round_start";
pub const ROUND_LANDED: &str = "round_landed";
pub const LANDED: &str = "landed";

/// What a graph asked the game to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScriptCommand {
    /// Raise a gust of this share of the mean speed.
    Gust {
        strength: f32,
    },
    Unlock(Round),
    Finish,
    CallTen,
    CrowdCheer,
    LachieLine,
}

/// What graphs read, and the commands they leave.
#[derive(Clone, Debug)]
pub struct ScriptCtx {
    pub round: Option<Round>,
    pub gust_max: f32,
    pub gust_every_min_s: f32,
    pub gust_every_max_s: f32,
    pub score: f32,
    pub ten_at: f32,
    rng: Rng,
    pub out: Vec<ScriptCommand>,
}

impl ScriptCtx {
    fn new(seed: u64) -> Self {
        Self {
            round: None,
            gust_max: 0.0,
            gust_every_min_s: 1.0,
            gust_every_max_s: 1.0,
            score: 0.0,
            ten_at: 9.5,
            rng: Rng::stream(seed, StreamId::from_name("spd.scripts")),
            out: Vec::new(),
        }
    }
}

fn float(v: f32) -> Value {
    Value::Float(f64::from(v))
}

/// The host API the graphs are checked against.
pub fn bindings() -> Result<HostBindings<ScriptCtx>, ScriptError> {
    let mut b = HostBindings::new(API_VERSION);
    b.property("spd.round.number", PinType::Int, |c: &ScriptCtx| {
        Value::Int(c.round.map_or(0, |r| r.index() as i64 + 1))
    })?;
    b.property("spd.round.count", PinType::Int, |_| {
        Value::Int(Round::ALL.len() as i64)
    })?;
    b.property("spd.round.is_night", PinType::Bool, |c: &ScriptCtx| {
        Value::Bool(c.round.is_some_and(Round::is_night))
    })?;
    b.property("spd.round.gust_max", PinType::Float, |c: &ScriptCtx| {
        float(c.gust_max)
    })?;
    b.property(
        "spd.round.gust_every_min_s",
        PinType::Float,
        |c: &ScriptCtx| float(c.gust_every_min_s),
    )?;
    b.property(
        "spd.round.gust_every_max_s",
        PinType::Float,
        |c: &ScriptCtx| float(c.gust_every_max_s),
    )?;
    b.property("spd.landing.score", PinType::Float, |c: &ScriptCtx| {
        float(c.score)
    })?;
    b.property("spd.landing.ten_at", PinType::Float, |c: &ScriptCtx| {
        float(c.ten_at)
    })?;
    b.function(
        "spd.random",
        &[],
        Some(PinType::Float),
        |c: &mut ScriptCtx, _| Ok(Some(float(c.rng.f32()))),
    )?;
    b.function(
        "spd.wind.gust",
        &[("strength", PinType::Float)],
        None,
        |c: &mut ScriptCtx, args| {
            let strength = args.first().and_then(|v| v.as_float()).unwrap_or(0.0) as f32;
            c.out.push(ScriptCommand::Gust { strength });
            Ok(None)
        },
    )?;
    b.function(
        "spd.unlock",
        &[("round", PinType::Int)],
        None,
        |c: &mut ScriptCtx, args| {
            let n = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            match usize::try_from(n - 1).ok().and_then(Round::from_index) {
                Some(r) => {
                    c.out.push(ScriptCommand::Unlock(r));
                    Ok(None)
                }
                None => Err(format!("spd.unlock: no round {n}")),
            }
        },
    )?;
    let command = |b: &mut HostBindings<ScriptCtx>, name: &str, cmd: ScriptCommand| {
        b.function(name, &[], None, move |c: &mut ScriptCtx, _| {
            c.out.push(cmd);
            Ok(None)
        })
    };
    command(&mut b, "spd.finish", ScriptCommand::Finish)?;
    command(&mut b, "spd.call_ten", ScriptCommand::CallTen)?;
    command(&mut b, "spd.crowd.cheer", ScriptCommand::CrowdCheer)?;
    command(&mut b, "spd.lachie.line", ScriptCommand::LachieLine)?;
    Ok(b)
}

/// The three graphs, loaded and running.
pub struct Scripts {
    host: ScriptHost,
    bindings: HostBindings<ScriptCtx>,
    pub ctx: ScriptCtx,
    pub modules: Vec<(&'static str, ScriptModuleId)>,
}

impl Scripts {
    /// Compiles and loads the shipped graphs.
    pub fn new(seed: u64) -> Result<Self, ScriptError> {
        let bindings = bindings()?;
        let mut host = ScriptHost::new();
        let mut modules = Vec::new();
        for (name, path, text) in [
            ("wind", "content/scripts/wind.mgraph", WIND_GRAPH),
            (
                "tier-gates",
                "content/scripts/tier-gates.mgraph",
                TIER_GATES_GRAPH,
            ),
            (
                "landing-call",
                "content/scripts/landing-call.mgraph",
                LANDING_CALL_GRAPH,
            ),
        ] {
            let graph = ScriptGraph::load(path, text)?;
            let program = GraphCompiler::compile_or_error(&graph, bindings.api())?;
            modules.push((name, host.load_graph_named(name, &program)?));
        }
        Ok(Self {
            host,
            bindings,
            ctx: ScriptCtx::new(seed),
            modules,
        })
    }

    /// Queues a custom event for the next tick.
    pub fn raise(&mut self, name: &str) {
        self.host.raise_custom(name);
    }

    /// Runs one fixed tick and returns the graphs' commands. Faults are returned as errors.
    pub fn tick(
        &mut self,
        tick: u64,
        dt: f64,
        wind: &WindField,
    ) -> (Vec<ScriptCommand>, Vec<String>) {
        let env = TickEnv::fixed(tick, dt).with_wind(wind);
        let report = self.host.tick(&mut self.ctx, &mut self.bindings, &env);
        let faults = report
            .faults
            .into_iter()
            .map(|(id, msg)| format!("{id:?}: {msg}"))
            .collect();
        (std::mem::take(&mut self.ctx.out), faults)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Scripts, ticks: u64, from: u64) -> Vec<ScriptCommand> {
        let wind = WindField::calm();
        let mut out = Vec::new();
        for t in from..from + ticks {
            let (cmds, faults) = s.tick(t, 1.0 / 60.0, &wind);
            assert!(faults.is_empty(), "{faults:?}");
            out.extend(cmds);
        }
        out
    }

    #[test]
    fn the_graphs_compile_against_the_host_api() {
        let s = Scripts::new(1).unwrap();
        assert_eq!(s.modules.len(), 3);
    }

    #[test]
    fn tier_gates_unlock_the_next_round_and_finish_on_the_night_run() {
        let mut s = Scripts::new(1).unwrap();
        s.ctx.round = Some(Round::TierTwo);
        s.raise(ROUND_LANDED);
        assert_eq!(
            run(&mut s, 1, 0),
            vec![ScriptCommand::Unlock(Round::TierThree)]
        );
        s.ctx.round = Some(Round::NightRun);
        s.raise(ROUND_LANDED);
        assert_eq!(run(&mut s, 1, 1), vec![ScriptCommand::Finish]);
    }

    #[test]
    fn landing_call_cheers_calls_ten_and_lachie_speaks_once() {
        let mut s = Scripts::new(1).unwrap();
        s.ctx.round = Some(Round::TierOne);
        s.ctx.score = 10.0;
        s.raise(LANDED);
        assert_eq!(run(&mut s, 120, 0), vec![ScriptCommand::CrowdCheer]);
        s.ctx.round = Some(Round::NightRun);
        s.ctx.score = 9.6;
        s.raise(LANDED);
        let night = run(&mut s, 120, 120);
        assert_eq!(
            night,
            vec![
                ScriptCommand::CrowdCheer,
                ScriptCommand::CallTen,
                ScriptCommand::LachieLine
            ]
        );
        s.ctx.score = 7.0;
        s.raise(LANDED);
        assert_eq!(run(&mut s, 120, 240), vec![ScriptCommand::CrowdCheer]);
    }

    #[test]
    fn the_wind_schedule_raises_gusts_inside_the_interval() {
        let mut s = Scripts::new(3).unwrap();
        s.ctx.round = Some(Round::TierTwo);
        s.ctx.gust_max = 0.5;
        s.ctx.gust_every_min_s = 6.0;
        s.ctx.gust_every_max_s = 10.0;
        let wind = WindField::calm();
        s.raise(ROUND_START);
        let mut times = Vec::new();
        for t in 0..60 * 60 {
            let (cmds, faults) = s.tick(t, 1.0 / 60.0, &wind);
            assert!(faults.is_empty(), "{faults:?}");
            for c in cmds {
                let ScriptCommand::Gust { strength } = c else {
                    panic!("{c:?}")
                };
                assert!((0.25..=0.5).contains(&strength), "{strength}");
                times.push(t as f64 / 60.0);
            }
        }
        assert!(times.len() >= 5, "{times:?}");
        for pair in times.windows(2) {
            let gap = pair[1] - pair[0];
            assert!((5.9..=10.1).contains(&gap), "{times:?}");
        }
        assert!((5.9..=10.1).contains(&times[0]), "{times:?}");
    }
}
