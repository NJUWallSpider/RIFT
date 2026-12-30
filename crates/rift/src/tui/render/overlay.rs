use super::Ctx;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph},
};

/// The mark: a heavy slab split by a rift, drawn in block glyphs.
const MARK: [(&str, &str, &str); 6] = [
    ("██████████", "╱", " ██████"),
    (" ████████", "╱╱", "█████ "),
    ("  ██████", "╱╱", "█████  "),
    ("   ███", "╱╱", " █████   "),
    ("    ", "╱╱", "  █████    "),
    ("  ", "╱", "  ██████     "),
];

const WORD: [&str; 5] = [
    "█▀▀█ ▀█▀ █▀▀▀ ▀▀█▀▀",
    "█▄▄▀  █  █▄▄    █  ",
    "█  █  █  █      █  ",
    "▀  ▀ ▀▀▀ ▀      ▀  ",
    "",
];

pub fn splash(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let p = cx.p;
    let height = 11;
    let [_, middle, _] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(height),
        Constraint::Fill(1),
    ])
    .areas(area);
    let mut lines: Vec<Line> = Vec::new();
    for (index, (left, rift, right)) in MARK.iter().enumerate() {
        let word = WORD.get(index.saturating_sub(1)).copied().unwrap_or("");
        let word = if index == 0 { "" } else { word };
        lines.push(
            Line::from(vec![
                Span::styled(*left, Style::new().fg(p.foreground)),
                Span::styled(*rift, Style::new().fg(p.rift).add_modifier(Modifier::BOLD)),
                Span::styled(*right, Style::new().fg(p.foreground)),
                Span::raw("    "),
                Span::styled(
                    format!("{word:<20}"),
                    Style::new().fg(p.foreground).add_modifier(Modifier::BOLD),
                ),
            ])
            .centered(),
        );
    }
    lines.push(Line::default());
    lines.push(
        Line::styled(
            cx.t("Algorithms on Demand", "按需设计算法"),
            Style::new().fg(p.foreground).add_modifier(Modifier::BOLD),
        )
        .centered(),
    );
    lines.push(
        Line::styled(
            cx.t(
                "Verifiable solve-time algorithm design",
                "可验证的求解时算法设计",
            ),
            cx.muted(),
        )
        .centered(),
    );
    lines.push(Line::default());
    lines.push(
        Line::styled(
            if cx.state.baseline.status == rift_core::state::LaneStatus::Disabled {
                cx.t("Preparing Adaptive…", "正在准备自适应路线…")
            } else {
                cx.t("Starting both lanes…", "正在启动两条路线…")
            },
            cx.faint(),
        )
        .centered(),
    );
    if area.width < 60 {
        lines.drain(..MARK.len());
    }
    frame.render_widget(Paragraph::new(lines), middle);
}

pub fn confirm(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let title = cx.t("Stop this solve?", "停止本次求解？");
    let choices = cx.t("Enter Stop  ·  Esc Continue", "Enter 停止  ·  Esc 继续");
    if area.width < 36 || area.height < 5 {
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled(
                    cx.t("Enter stop / Esc back", "Enter 停止 / Esc 继续"),
                    cx.label(),
                ),
                Line::styled(title, cx.fg()),
            ]),
            area,
        );
        return;
    }
    let w = area.width.min(48);
    let panel = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - 5) / 2,
        w,
        5,
    );
    frame.render_widget(Clear, panel);
    let border = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(cx.p.warning));
    let body = Paragraph::new(vec![
        Line::styled(title, cx.fg().add_modifier(Modifier::BOLD)).centered(),
        Line::styled(
            cx.t("Checked solutions will be kept.", "已检查的解将保留。"),
            cx.muted(),
        )
        .centered(),
        Line::styled(choices, Style::new().fg(cx.p.warning)).centered(),
    ])
    .block(border)
    .style(Style::new().bg(cx.p.surface));
    frame.render_widget(body, panel);
}

pub fn help(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let replay = cx.app.replay.is_some();
    let mut rows = Vec::new();
    if replay {
        rows.extend([
            ("Space", cx.t("Pause, play or restart", "暂停、播放或重播")),
            (
                "←  →",
                cx.t("Step through recorded milestones", "跳到前后关键事件"),
            ),
            ("+  -  R", cx.t("Change speed or restart", "变速或从头回放")),
            (
                "1 – 5",
                cx.t(
                    "Dashboard, Notes, Baseline, Timeline, Proof",
                    "仪表盘、讲解、基线、时间线、证明",
                ),
            ),
        ]);
    } else {
        rows.push((
            "1 – 5",
            cx.t(
                "Dashboard, Observer, Baseline, Timeline, Proof",
                "仪表盘、观察员、基线、时间线、证明",
            ),
        ));
    }
    rows.extend([
        ("Tab", cx.t("Next view", "下一个视图")),
        ("Esc", cx.t("Back to overview", "返回总览")),
        (
            "↑ ↓  j k",
            cx.t("Scroll the current stream", "滚动当前内容"),
        ),
        ("F", cx.t("Toggle follow", "切换跟随")),
        ("T", cx.t("Switch light or dark", "切换浅色或深色")),
        ("PgUp PgDn", cx.t("Scroll a page", "翻页")),
        ("Home End", cx.t("Start or end", "开头或末尾")),
        if replay {
            ("Q  Ctrl+C", cx.t("Exit offline replay", "退出离线回放"))
        } else if let Some(message) = super::action_hint(cx) {
            ("", message)
        } else if cx.app.interaction == super::Interaction::Saved {
            (
                "Q  Ctrl+C",
                cx.t("Close (results are saved)", "退出（结果已保存）"),
            )
        } else {
            (
                "Q  Ctrl+C",
                cx.t(
                    "Q asks first. Ctrl+C stops immediately.",
                    "Q 先确认，Ctrl+C 立即停止求解。",
                ),
            )
        },
        ("?", cx.t("Close help", "关闭帮助")),
    ]);
    if area.height < rows.len() as u16 + 4 {
        rows.retain(|(k, _)| {
            matches!(
                *k,
                "Space" | "←  →" | "+  -  R" | "1 – 5" | "Q  Ctrl+C" | "?"
            )
        });
    }
    if area.height >= rows.len() as u16 + 7 && area.width >= 62 {
        rows.extend([
            (
                "Primal",
                cx.t(
                    "Best checked feasible objective",
                    "通过候选检查的最佳可行解目标值",
                ),
            ),
            (
                "Dual",
                cx.t(
                    "Lower bound for min, upper bound for max",
                    "最小化看下界，最大化看上界",
                ),
            ),
            (
                "Gap",
                cx.t(
                    "Relative distance between Primal and Dual",
                    "原始界与对偶界之间的相对间隙",
                ),
            ),
        ]);
    }
    let mut lines = vec![Line::default()];
    lines.extend(rows.into_iter().map(|(key, text)| {
        Line::from(vec![
            Span::styled(
                format!("  {key:<11}"),
                Style::new().fg(cx.p.rift).add_modifier(Modifier::BOLD),
            ),
            Span::styled(text, cx.fg()),
        ])
    }));
    lines.push(Line::default());
    let [_, row, _] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(lines.len() as u16 + 2),
        Constraint::Fill(1),
    ])
    .areas(area);
    let [_, popup, _] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Max(64),
        Constraint::Fill(1),
    ])
    .areas(row);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .border_style(Style::new().fg(cx.p.hairline))
                    .title(Line::from(vec![
                        Span::styled(" ╱ ", Style::new().fg(cx.p.rift)),
                        Span::styled(cx.t("Keys ", "按键 "), cx.label()),
                    ])),
            )
            .style(Style::new().bg(cx.p.surface).fg(cx.p.foreground)),
        popup,
    );
}
