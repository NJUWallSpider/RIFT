use super::theme::{Mode, Palette};
use super::{Lang, Preferences};
use anyhow::{Context, Result, bail};
use crossterm::{
    cursor::Show,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Layout, Margin, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph, Wrap},
};
use std::io::{self, Write};

pub(crate) enum SolverRow {
    Ready(String, &'static str),
    Missing(String),
    LocalRequired(String),
    Invalid(String, String),
}

impl SolverRow {
    pub(crate) fn summary(&self, zh: bool) -> String {
        match self {
            Self::Ready(label, source) => format!("{label} · {source}"),
            Self::Missing(label) => {
                format!("{label} · {}", t(zh, "available to install", "可安装"))
            }
            Self::LocalRequired(label) => {
                format!("{label} · {}", t(zh, "install from vendor", "请从厂商安装"))
            }
            Self::Invalid(label, reason) => format!("{label} · {reason}"),
        }
    }
}

pub(crate) struct Choice {
    pub label: String,
    pub selected: bool,
}

pub(crate) struct Review {
    pub required: Vec<String>,
    pub python_packages: Vec<String>,
    pub solvers: Vec<SolverRow>,
    pub choices: Vec<Choice>,
}

pub(crate) fn confirm(mut review: Review, ui: Preferences) -> Result<Vec<bool>> {
    let zh = ui.lang == Lang::Zh;
    let (width, height) = terminal::size().unwrap_or((0, 0));
    if width < 68 || height < 22 || std::env::var_os("TERM").is_none_or(|term| term == "dumb") {
        return confirm_plain(review, zh);
    }

    let palette = Palette::from(Mode::resolve(ui.theme));
    let mut screen = Screen::enter()?;
    let mut focused = 0;
    let mut show_packages = review.choices.is_empty() && !review.python_packages.is_empty();
    loop {
        screen
            .0
            .draw(|frame| draw(frame, &review, focused, show_packages, palette, zh))?;
        match event::read()? {
            Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('n' | 'N' | 'q') => return decline(&review, zh),
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        return decline(&review, zh);
                    }
                    KeyCode::Char('y' | 'Y') if show_packages && !review.choices.is_empty() => {
                        show_packages = false;
                    }
                    KeyCode::Char('y' | 'Y') => return Ok(selection(review)),
                    KeyCode::Char('p' | 'P') if !review.python_packages.is_empty() => {
                        show_packages = !show_packages;
                    }
                    KeyCode::Up => focused = focused.saturating_sub(1),
                    KeyCode::Down => {
                        focused = (focused + 1).min(review.choices.len().saturating_sub(1))
                    }
                    KeyCode::Char(' ')
                        if !show_packages && let Some(choice) = review.choices.get_mut(focused) =>
                    {
                        choice.selected = !choice.selected;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn selection(review: Review) -> Vec<bool> {
    review
        .choices
        .into_iter()
        .map(|choice| choice.selected)
        .collect()
}

fn decline(review: &Review, zh: bool) -> Result<Vec<bool>> {
    if review.required.is_empty() {
        return Ok(vec![false; review.choices.len()]);
    }
    bail!("{}", t(zh, "download cancelled", "已取消下载"));
}

fn confirm_plain(mut review: Review, zh: bool) -> Result<Vec<bool>> {
    let mut output = io::stderr().lock();
    writeln!(output, "RIFT  /  {}", t(zh, "Setup", "初始化"))?;
    for solver in &review.solvers {
        writeln!(output, "  {}", solver.summary(zh))?;
    }
    for choice in &mut review.choices {
        let hint = if choice.selected { "[Y/n]" } else { "[y/N]" };
        write!(
            output,
            "  {} {} {hint} ",
            t(zh, "Include", "加入"),
            choice.label
        )?;
        output.flush()?;
        let answer = read_line()?;
        if !answer.trim().is_empty() || !choice.selected {
            choice.selected = affirmative(&answer);
        }
    }
    let pending: Vec<_> = review
        .required
        .iter()
        .map(String::as_str)
        .chain(
            review
                .choices
                .iter()
                .filter(|choice| choice.selected)
                .map(|choice| choice.label.as_str()),
        )
        .collect();
    if pending.is_empty() {
        return Ok(selection(review));
    }
    writeln!(
        output,
        "\n  {} {}",
        t(zh, "Downloads ·", "将下载 ·"),
        pending.join(", ")
    )?;
    if !review.python_packages.is_empty() {
        writeln!(
            output,
            "  Adaptive Python · {}",
            review.python_packages.join(", ")
        )?;
    }
    write!(
        output,
        "  {} [y/N] ",
        t(zh, "Approve download?", "确认下载？")
    )?;
    output.flush()?;
    if affirmative(&read_line()?) {
        Ok(selection(review))
    } else {
        decline(&review, zh)
    }
}

fn read_line() -> io::Result<String> {
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(answer)
}

fn affirmative(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn t(zh: bool, english: &'static str, chinese: &'static str) -> &'static str {
    if zh { chinese } else { english }
}

fn draw(
    frame: &mut Frame<'_>,
    review: &Review,
    focused: usize,
    show_packages: bool,
    palette: Palette,
    zh: bool,
) {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::new().bg(palette.background)),
        area,
    );
    let inner = area.inner(Margin {
        horizontal: 2,
        vertical: 1,
    });
    let [header, content, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(1),
        Constraint::Length(2),
    ])
    .areas(inner);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    "RIFT",
                    Style::new().fg(palette.rift).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  /  {}", t(zh, "Setup", "初始化")),
                    Style::new().fg(palette.foreground),
                ),
            ]),
            Line::styled(
                t(
                    zh,
                    "Review the plan before downloading.",
                    "确认清单后才会开始下载。",
                ),
                Style::new().fg(palette.muted),
            ),
        ]),
        header,
    );
    let [left, right] = if review.choices.is_empty() && !show_packages {
        [content, Rect::default()]
    } else {
        Layout::horizontal([Constraint::Percentage(51), Constraint::Percentage(49)])
            .spacing(1)
            .areas(content)
    };
    let [required_area, local_area] = Layout::vertical([
        Constraint::Length((review.required.len() as u16 + 2).max(4)),
        Constraint::Min(4),
    ])
    .areas(left);
    let required: Vec<_> = if review.required.is_empty() {
        vec![Line::styled(
            t(zh, "Required files are ready", "必需文件已就绪"),
            Style::new().fg(palette.ok),
        )]
    } else {
        review
            .required
            .iter()
            .map(|label| {
                Line::from(vec![
                    Span::styled("· ", Style::new().fg(palette.rift)),
                    Span::raw(label),
                ])
            })
            .collect()
    };
    panel(
        frame,
        required_area,
        t(zh, " Required ", " 必需下载 "),
        required,
        palette,
    );

    let local: Vec<_> = review
        .solvers
        .iter()
        .filter_map(|solver| match solver {
            SolverRow::Ready(name, source) => Some(Line::from(vec![
                Span::styled("✓ ", Style::new().fg(palette.ok)),
                Span::raw(name),
                Span::styled(format!("  {source}"), Style::new().fg(palette.muted)),
            ])),
            SolverRow::Invalid(name, reason) => Some(Line::styled(
                format!("! {name}  {reason}"),
                Style::new().fg(palette.warning),
            )),
            SolverRow::LocalRequired(name) => Some(Line::styled(
                format!("{name}  {}", t(zh, "Install from vendor", "请从厂商安装")),
                Style::new().fg(palette.muted),
            )),
            SolverRow::Missing(_) => None,
        })
        .collect();
    if !review.solvers.is_empty() {
        panel(
            frame,
            local_area,
            t(zh, " Detected solvers ", " 已检测的求解器 "),
            local,
            palette,
        );
    }

    if show_packages {
        panel(
            frame,
            right,
            t(zh, " Adaptive Python packages ", " Adaptive Python 包 "),
            review.python_packages.iter().map(Line::raw).collect(),
            palette,
        );
    } else if !review.choices.is_empty() {
        let choices = review
            .choices
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                let marker = if choice.selected { "[x]" } else { "[ ]" };
                let cursor = if focused == index { "›" } else { " " };
                let style = if focused == index {
                    Style::new()
                        .fg(palette.rift)
                        .bg(palette.surface)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(palette.foreground)
                };
                Line::styled(format!("{cursor} {marker}  {}", choice.label), style)
            })
            .chain([
                Line::default(),
                Line::styled(
                    t(zh, "↑/↓  Move    Space  Select", "↑/↓  移动    空格  选择"),
                    Style::new().fg(palette.muted),
                ),
            ])
            .collect();
        panel(
            frame,
            right,
            t(zh, " Optional solvers ", " 可选求解器 "),
            choices,
            palette,
        );
    }
    let count = review.required.len()
        + review
            .choices
            .iter()
            .filter(|choice| choice.selected)
            .count();
    let approve = if show_packages && !review.choices.is_empty() {
        t(zh, "Review selection", "查看下载选项")
    } else if count == 0 {
        t(zh, "Continue", "继续")
    } else {
        t(zh, "Approve downloads", "确认下载")
    };
    let mut footer_lines = vec![Line::from(vec![
        Span::styled(
            " Y ",
            Style::new()
                .fg(palette.background)
                .bg(palette.rift)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!("  {approve}    ")),
        Span::styled(
            t(zh, "Esc  Cancel", "Esc  取消"),
            Style::new().fg(palette.muted),
        ),
    ])];
    if !review.python_packages.is_empty() {
        let hint = if show_packages {
            t(zh, " P  Hide Python packages", " P  收起 Python 包清单")
        } else {
            t(zh, " P  View Python packages", " P  查看 Python 包清单")
        };
        footer_lines.push(Line::styled(hint, Style::new().fg(palette.muted)));
    }
    frame.render_widget(
        Paragraph::new(footer_lines).style(Style::new().fg(palette.foreground)),
        footer,
    );
}

fn panel(frame: &mut Frame<'_>, area: Rect, title: &str, lines: Vec<Line<'_>>, palette: Palette) {
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::new().fg(palette.foreground))
            .wrap(Wrap { trim: true })
            .block(
                Block::default()
                    .title(Span::styled(title, Style::new().fg(palette.foreground)))
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::new().fg(palette.hairline)),
            ),
        area,
    );
}

struct Screen(Terminal<CrosstermBackend<io::Stderr>>);

impl Screen {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode().context("enable setup terminal raw mode")?;
        let screen = (|| -> Result<Self> {
            execute!(io::stderr(), EnterAlternateScreen)?;
            let mut terminal = Terminal::new(CrosstermBackend::new(io::stderr()))?;
            terminal.hide_cursor()?;
            Ok(Self(terminal))
        })();
        if screen.is_err() {
            Self::restore();
        }
        screen
    }

    fn restore() {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(io::stderr(), LeaveAlternateScreen, Show);
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        Self::restore();
    }
}
