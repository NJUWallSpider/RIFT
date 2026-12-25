//! An offline, guided reading of one recorded solve. There is no model, prompt,
//! solver process or proof submission channel in this mode.
mod recording;
use super::{
    Screen,
    app::{App, Feeds, Info, View},
    render,
    text::Lang,
    theme::Mode,
};
use crate::config::Theme;
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use recording::Recording;
use std::{
    io::{self, IsTerminal, Write},
    time::{Duration, Instant},
};

struct Chapter {
    /// Original session clock and compressed presentation clock, respectively.
    at: u64,
    show: u64,
    compact: (&'static str, &'static str),
    en: &'static str,
    zh: &'static str,
}

impl Chapter {
    /// Two explanations illustrate the strategy while the proof is being built.
    /// Their positions in the tour are not timestamps of algorithm discovery.
    fn stamp(&self, lang: Lang) -> String {
        if matches!(self.at, 180993 | 278590) {
            format!("{:>9}", lang.pick("Method", "算法讲解"))
        } else {
            format!("{:7.3} s", self.at as f64 / 1000.)
        }
    }
}

const CHAPTERS: &[Chapter] = &[
    Chapter {
        at: 0,
        show: 0,
        compact: ("HiGHS and the agent start.", "两路并行求解。"),
        en: "Minimize an integer objective. HiGHS and an agent work on the same 74-variable model.",
        zh: "最小化一个整数目标。HiGHS 和 Agent 并行求解同一个含 74 个变量的模型。",
    },
    Chapter {
        at: 387,
        show: 2200,
        compact: (
            "HiGHS improves 10,512 to 74.",
            "HiGHS 把目标值从 10,512 降至 74。",
        ),
        en: "HiGHS improves the feasible objective from 10,512 to 74. Its lower bound is still 0.",
        zh: "HiGHS 将可行解目标值从 10,512 改进到 74，下界仍为 0。",
    },
    Chapter {
        at: 5731,
        show: 5000,
        compact: (
            "Best solution 22, lower bound 0.",
            "最优可行解 22，下界 0。",
        ),
        en: "The incumbent reaches 22. A smaller positive objective alone cannot close the gap against 0.",
        zh: "最优可行解的目标值降至 22。只要下界仍是 0，正的目标值就无法缩小相对间隙。",
    },
    Chapter {
        at: 41661,
        show: 8300,
        compact: ("The first model fails to compile.", "第一版模型编译失败。"),
        en: "The first Lean model fails to compile. The agent revises it while HiGHS keeps searching.",
        zh: "第一版 Lean 模型编译失败。Agent 修改模型，HiGHS 继续搜索。",
    },
    Chapter {
        at: 52172,
        show: 11200,
        compact: ("Revision 2 matches the MPS.", "第二版模型与 MPS 一致。"),
        en: "Revision 2 matches all 74 columns and 7 rows. A proof can now refer to this model.",
        zh: "第二版模型的 74 列、7 行均与原始输入一致。后续证明可以引用这个模型。",
    },
    Chapter {
        at: 88580,
        show: 14500,
        compact: ("Can a solution beat 1?", "目标值能否小于 1？"),
        en: "The agent finds a feasible solution of value 1. For this integer objective, only 0 could improve it.",
        zh: "Agent 找到目标值为 1 的可行解。目标为非负整数，只有目标值 0 可能更好。",
    },
    Chapter {
        at: 93040,
        show: 17900,
        compact: ("A bound of 1 needs proof.", "所报下界 1 仍需证明。"),
        en: "The agent reports a bound of 1. RIFT requires a proof of at least 0.9999 to meet the 0.01% target.",
        zh: "Agent 报告下界 1。要达到 0.01% 的相对间隙目标，RIFT 要求证明下界至少为 0.9999。",
    },
    Chapter {
        at: 180993,
        show: 22300,
        compact: ("Search four groups of variables.", "把变量分成四组搜索。"),
        en: "The agent combines seven equations into one congruence and searches four groups of binary variables.",
        zh: "Agent 把七个等式合并成一个同余条件，将 60 个二元变量分为四组搜索。",
    },
    Chapter {
        at: 278590,
        show: 26300,
        compact: ("Rule out objective 0.", "排除目标值为 0 的可能。"),
        en: "The proof must show that the search covers every possible assignment with objective 0.",
        zh: "证明需要说明专用搜索覆盖了所有可能使目标值为 0 的二元赋值。",
    },
    Chapter {
        at: 331163,
        show: 30000,
        compact: ("RIFT checks the proof.", "正在独立核验证明。"),
        en: "Proof submitted. RIFT checks the proof and its dependencies against the bound model.",
        zh: "证明已提交。RIFT 正在对照已绑定模型核验这份证明及其依赖。",
    },
    Chapter {
        at: 331429,
        show: 32700,
        compact: ("Proof accepted at 331.429 s.", "331.429 秒时证明通过。"),
        en: "Proof accepted. The certified lower bound is 0.9999. HiGHS alone still has a lower bound of 0.",
        zh: "证明验收通过。可采信下界为 0.9999，此时 HiGHS 的下界仍为 0。",
    },
    Chapter {
        at: 331920,
        show: 35700,
        compact: ("Gap target met with proof.", "证明通过，间隙达标。"),
        en: "The checked proof closes the gap to 0.01%. The end-to-end solve took 332.21 seconds.",
        zh: "证明通过后，间隙降至 0.01%。计入会话外开销，端到端求解用时为 332.21 秒。",
    },
];

#[derive(Clone, Copy)]
pub struct Playback {
    position: u64,
    paused: bool,
    speed: usize,
}

const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];

impl Default for Playback {
    fn default() -> Self {
        Self {
            position: 0,
            paused: false,
            speed: 2,
        }
    }
}

impl Playback {
    pub fn index(self) -> usize {
        CHAPTERS.partition_point(|c| c.show <= self.position) - 1
    }

    pub fn finished(self) -> bool {
        self.index() + 1 == CHAPTERS.len()
    }

    pub fn elapsed(self) -> u64 {
        let i = self.index();
        let c = &CHAPTERS[i];
        let Some(next) = CHAPTERS.get(i + 1) else {
            return c.at;
        };
        c.at + (next.at - c.at) * (self.position - c.show) / (next.show - c.show)
    }

    pub fn label(self, lang: Lang) -> String {
        let state = if self.finished() {
            lang.pick("End", "结束").to_string()
        } else if self.paused {
            lang.pick("Paused", "暂停").to_string()
        } else {
            format!("{}×", SPEEDS[self.speed])
        };
        format!("{:02}/{}  {state}", self.index() + 1, CHAPTERS.len())
    }

    pub fn guide(self, lang: Lang, compact: bool) -> &'static str {
        let c = &CHAPTERS[self.index()];
        if compact {
            lang.pick(c.compact.0, c.compact.1)
        } else {
            lang.pick(c.en, c.zh)
        }
    }

    pub fn action(self, lang: Lang) -> &'static str {
        if self.finished() {
            lang.pick("Restart", "重播")
        } else if self.paused {
            lang.pick("Play", "播放")
        } else {
            lang.pick("Pause", "暂停")
        }
    }

    fn tick(&mut self, delta: Duration) {
        if !self.paused && !self.finished() {
            self.position = (self.position
                + (delta.as_secs_f64() * 1000.0 * SPEEDS[self.speed]).round() as u64)
                .min(CHAPTERS.last().unwrap().show);
        }
    }

    /// Seeking always pauses, so a reader can inspect the exact milestone.
    fn handle(&mut self, key: KeyCode) -> bool {
        let last = CHAPTERS.len() - 1;
        match key {
            KeyCode::Char(' ') if self.finished() => {
                self.position = 0;
                self.paused = false;
            }
            KeyCode::Char(' ') => self.paused = !self.paused,
            KeyCode::Left | KeyCode::Right => {
                let i = if key == KeyCode::Left {
                    self.index().saturating_sub(1)
                } else {
                    (self.index() + 1).min(last)
                };
                self.position = CHAPTERS[i].show;
                self.paused = true;
            }
            KeyCode::Char('r' | 'R') => {
                self.position = 0;
                self.paused = false;
            }
            KeyCode::Char('+' | '=') => self.speed = (self.speed + 1).min(SPEEDS.len() - 1),
            KeyCode::Char('-') => self.speed = self.speed.saturating_sub(1),
            _ => return false,
        }
        true
    }
}

pub(super) fn notes(cx: &render::Ctx<'_>) -> Vec<ratatui::text::Line<'static>> {
    use ratatui::text::{Line, Span};
    let mut lines = vec![Line::styled(
        cx.t(
            "Recorded session time · explanations describe the method",
            "原始会话时间 · 文字为算法讲解",
        ),
        cx.label(),
    )];
    for c in CHAPTERS.iter().take_while(|c| c.at <= cx.elapsed) {
        lines.push(Line::default());
        lines.push(Line::from(vec![
            Span::styled(format!(" {}  ", c.stamp(cx.app.lang)), cx.muted()),
            Span::styled(cx.t(c.en, c.zh), cx.fg()),
        ]));
    }
    lines
}

fn next_steps(lang: Lang) -> String {
    let exe = super::command_name();
    match lang {
        Lang::En => format!(
            "Try {exe} start for a live example or {exe} start model.mps for your own file."
        ),
        Lang::Zh => {
            format!("运行 {exe} start 实跑示例，或用 {exe} start model.mps 求解自己的模型。")
        }
    }
}

fn text_tour(lang: Lang, mut out: impl Write) -> io::Result<()> {
    writeln!(
        out,
        "RIFT / markshare2  ·  {}",
        lang.pick(
            "Offline replay · recorded session times",
            "离线回放 · 原始会话时间"
        )
    )?;
    for c in CHAPTERS {
        writeln!(out, "{}  {}", c.stamp(lang), lang.pick(c.en, c.zh))?;
    }
    writeln!(
        out,
        "{}",
        lang.pick(
            "Primal 1  |  Dual 0.9999  |  Gap 0.01%  |  Adaptive proof accepted at 331.429 s",
            "原始界 1  |  对偶界 0.9999  |  间隙 0.01%  |  自适应证明于 331.429 秒通过验收"
        )
    )?;
    writeln!(out, "{}", next_steps(lang))
}

fn app(lang: Lang, mode: Mode) -> App {
    App {
        info: Info {
            model: "markshare2".into(),
            baseline: "HiGHS".into(),
            agent: "gpt-6.3-astra".into(),
            observer: false,
            time_limit_ms: 3_600_000,
            gap_limit: 1e-4,
            baseline_threads: 2,
            adaptive_threads: 6,
            memory_mib: None,
        },
        lang,
        mode,
        view: View::Overview,
        scroll: 0,
        scroll_end: Default::default(),
        page_size: Default::default(),
        follow: true,
        help: false,
        feeds: Feeds::new(lang, None),
        nodes: None,
        replay: Some(Playback::default()),
    }
}

pub fn run(plain: bool, language: Option<&str>, theme: Theme) -> Result<()> {
    let lang = Lang::from_setting(language.unwrap_or("auto"));
    if plain
        || !io::stdin().is_terminal()
        || !io::stdout().is_terminal()
        || std::env::var_os("TERM").is_some_and(|t| t == "dumb")
    {
        if let Err(e) = text_tour(lang, io::stdout().lock())
            && e.kind() != io::ErrorKind::BrokenPipe
        {
            return Err(e.into());
        }
        return Ok(());
    }
    let mut app = app(lang, Mode::resolve(theme));
    let mut recording = Recording::load(&app.info)?;
    let mut screen = Screen::enter()?;
    let mut playback = Playback::default();
    let mut last = Instant::now();
    loop {
        let now = Instant::now();
        if !app.help {
            playback.tick(now.duration_since(last));
        }
        last = now;
        app.replay = Some(playback);
        let ms = playback.elapsed();
        let (snapshot, points) = recording.seek(&mut app, ms);
        screen
            .terminal
            .draw(|f| render::draw(f, &app, snapshot, points, ms))?;
        if event::poll(Duration::from_millis(
            if playback.paused || playback.finished() || app.help {
                250
            } else {
                65
            },
        ))? && let Event::Key(key) = event::read()?
            && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
        {
            if !app.help && playback.handle(key.code) {
                last = Instant::now();
            } else if app.key(key) {
                break;
            }
        }
    }
    drop(screen);
    println!("{}", next_steps(lang));
    Ok(())
}

#[cfg(test)]
mod tests;
