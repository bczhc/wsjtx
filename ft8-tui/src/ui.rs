use chrono::Utc;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{ActivityItem, ActivityKind, App, Modal, Pane};

pub fn draw(f: &mut Frame, app: &mut App) {
    app.clamp_cursors();

    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4), // Top status bar (2 inner lines + border)
            Constraint::Min(8),    // Dual activity panes
            Constraint::Length(5), // Tx1-Tx6 + keybind/toast bar
        ])
        .split(f.area());

    draw_header(f, app, root[0]);
    draw_panes(f, app, root[1]);
    draw_footer(f, app, root[2]);

    if let Some(modal) = app.modal.clone() {
        draw_modal(f, app, &modal);
    }
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let now = Utc::now();
    let tr = app.status.tr_period.max(1) as i64;
    let total_secs = now.timestamp();
    let in_slot = (total_secs % tr) as usize;
    let slot_even = ((total_secs / tr) % 2) == 0;

    let bar_width = 12usize;
    let filled = ((in_slot + 1) * bar_width / tr as usize).min(bar_width);
    let progress_bar = format!(
        "{}{}",
        "█".repeat(filled),
        "░".repeat(bar_width - filled)
    );

    let freq_mhz = if app.status.dial_freq > 0 {
        format!("{:.4} MHz", app.status.dial_freq as f64 / 1_000_000.0)
    } else {
        "--- MHz".to_string()
    };

    let conn_span = if app.connected {
        Span::styled(
            " ● LIVE ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            " ○ WAIT ",
            Style::default()
                .fg(Color::White)
                .bg(Color::Red)
                .add_modifier(Modifier::BOLD),
        )
    };

    let period_style = if slot_even == app.status.tx_even && app.status.tx_enabled {
        Style::default()
            .fg(Color::LightRed)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Cyan)
    };

    let mut line1 = vec![
        conn_span,
        Span::raw(" "),
        Span::styled(
            format!(
                "{} {}",
                if app.status.band.is_empty() {
                    "--"
                } else {
                    &app.status.band
                },
                freq_mhz
            ),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" │ "),
        Span::styled(
            if app.status.mode.is_empty() {
                "FT8"
            } else {
                &app.status.mode
            },
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
    ];

    if !app.status.my_call.is_empty() {
        line1.push(Span::raw(" │ "));
        line1.push(Span::styled(
            format!("{} ({})", app.status.my_call, app.status.my_grid),
            Style::default().fg(Color::White),
        ));
    }

    line1.push(Span::raw(" │ UTC "));
    line1.push(Span::styled(
        now.format("%H:%M:%S").to_string(),
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    ));
    line1.push(Span::raw(" "));
    line1.push(Span::styled(
        format!(
            "[{progress_bar} {:02}/{:02}s {}]",
            in_slot,
            tr,
            if slot_even { "EVEN" } else { "ODD" }
        ),
        period_style,
    ));

    // Line 2: RX/TX DF, Hold, Even/Odd, DX, TX/DEC/Watchdog badges, Filters
    let mut line2 = Vec::new();
    if !app.connected {
        line2.push(Span::styled(
            &app.disconnect_reason,
            Style::default().fg(Color::Yellow),
        ));
    } else {
        line2.push(Span::styled(
            format!("RX:{}Hz ", app.status.rx_df),
            Style::default().fg(Color::Green),
        ));
        line2.push(Span::styled(
            format!("TX:{}Hz", app.status.tx_df),
            Style::default()
                .fg(Color::LightRed)
                .add_modifier(Modifier::BOLD),
        ));
        if app.status.hold_tx_freq {
            line2.push(Span::styled(
                " [HOLD]",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        line2.push(Span::raw(" │ "));
        line2.push(Span::styled(
            if app.status.tx_even {
                "TX:EVEN"
            } else {
                "TX:ODD"
            },
            Style::default().fg(Color::Magenta),
        ));
        line2.push(Span::raw(" │ "));
        if !app.status.dx_call.is_empty() {
            line2.push(Span::styled(
                format!(
                    "DX:{} ({}) RPT:{}",
                    app.status.dx_call, app.status.dx_grid, app.status.report
                ),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            line2.push(Span::styled("DX: ---", Style::default().fg(Color::DarkGray)));
        }
        line2.push(Span::raw(" │ "));

        if app.status.transmitting {
            line2.push(Span::styled(
                format!(" ▶ TX: {} ", app.status.tx_message),
                Style::default()
                    .fg(Color::White)
                    .bg(Color::Red)
                    .add_modifier(Modifier::BOLD),
            ));
        } else if app.status.tuning {
            line2.push(Span::styled(
                " ▶ TUNE ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
            ));
        } else if app.status.tx_enabled {
            line2.push(Span::styled(
                " ENABLE TX ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::LightRed)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            line2.push(Span::styled(
                " RX ONLY ",
                Style::default().fg(Color::Black).bg(Color::DarkGray),
            ));
        }

        if app.status.decoding {
            line2.push(Span::raw(" "));
            line2.push(Span::styled(
                " DEC ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ));
        }

        if app.status.tx_watchdog {
            line2.push(Span::raw(" "));
            line2.push(Span::styled(
                " WATCHDOG! ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ));
        }

        if app.cq_only {
            line2.push(Span::styled(
                " [CQ]",
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        if app.hide_b4 {
            line2.push(Span::styled(
                " [NO-B4]",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        if !app.search_query.is_empty() {
            line2.push(Span::styled(
                format!(" [/{}]", app.search_query),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ));
        }
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(Span::styled(
            format!(
                " FT8-TUI  BW:{}..{}Hz ",
                app.status.decode_freq_low, app.status.decode_freq_high
            ),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));

    let para = Paragraph::new(vec![Line::from(line1), Line::from(line2)]).block(block);
    f.render_widget(para, area);
}

fn draw_panes(f: &mut Frame, app: &mut App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(area);

    draw_band_activity(f, app, chunks[0]);
    draw_my_activity(f, app, chunks[1]);
}

fn draw_band_activity(f: &mut Frame, app: &mut App, area: Rect) {
    let active = app.active_pane == Pane::BandActivity;
    let indices = app.filtered_band_indices();
    let total = indices.len();

    let title = format!(
        " Band Activity ({}){} ",
        total,
        if !app.band_follow && total > 0 {
            " [PAUSED]"
        } else {
            ""
        }
    );

    let block = Block::default()
        .borders(Borders::ALL)
        .title(Span::styled(
            title,
            Style::default()
                .fg(if active { Color::Cyan } else { Color::Gray })
                .add_modifier(if active {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ))
        .border_style(Style::default().fg(if active {
            Color::Cyan
        } else {
            Color::DarkGray
        }));

    let inner = block.inner(area);
    app.band_list_area = inner;

    let visible_rows = inner.height as usize;
    let selected = if total == 0 {
        None
    } else {
        Some(app.band_cursor.min(total - 1))
    };

    // Compute scroll offset matching ratatui's ListState viewport behavior
    let offset = compute_scroll_offset(total, selected, app.band_scroll_offset, visible_rows);
    app.band_scroll_offset = offset;

    let items: Vec<ListItem> = indices
        .iter()
        .enumerate()
        .map(|(vis_idx, &real_idx)| {
            let item = &app.band_activity[real_idx];
            let is_sel = active && selected == Some(vis_idx);
            render_activity_item(item, is_sel, true)
        })
        .collect();

    let list = List::new(items).block(block);
    let mut state = ListState::default()
        .with_selected(selected)
        .with_offset(offset);
    f.render_stateful_widget(list, area, &mut state);
}

fn draw_my_activity(f: &mut Frame, app: &mut App, area: Rect) {
    let active = app.active_pane == Pane::MyActivity;
    let total = app.my_activity.len();

    let title = format!(
        " My Activity ({}){} ",
        total,
        if !app.my_follow && total > 0 {
            " [PAUSED]"
        } else {
            ""
        }
    );

    let block = Block::default()
        .borders(Borders::ALL)
        .title(Span::styled(
            title,
            Style::default()
                .fg(if active { Color::Cyan } else { Color::Gray })
                .add_modifier(if active {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ))
        .border_style(Style::default().fg(if active {
            Color::Cyan
        } else {
            Color::DarkGray
        }));

    let inner = block.inner(area);
    app.my_list_area = inner;

    let visible_rows = inner.height as usize;
    let selected = if total == 0 {
        None
    } else {
        Some(app.my_cursor.min(total - 1))
    };

    let offset = compute_scroll_offset(total, selected, app.my_scroll_offset, visible_rows);
    app.my_scroll_offset = offset;

    let items: Vec<ListItem> = app
        .my_activity
        .iter()
        .enumerate()
        .map(|(vis_idx, item)| {
            let is_sel = active && selected == Some(vis_idx);
            render_activity_item(item, is_sel, false)
        })
        .collect();

    let list = List::new(items).block(block);
    let mut state = ListState::default()
        .with_selected(selected)
        .with_offset(offset);
    f.render_stateful_widget(list, area, &mut state);
}

fn compute_scroll_offset(
    total: usize,
    selected: Option<usize>,
    prev_offset: usize,
    height: usize,
) -> usize {
    if height == 0 || total <= height {
        return 0;
    }
    let max_offset = total - height;
    let mut offset = prev_offset.min(max_offset);
    if let Some(sel) = selected {
        if sel < offset {
            offset = sel;
        } else if sel >= offset + height {
            offset = sel + 1 - height;
        }
    }
    offset.min(max_offset)
}

fn render_activity_item(item: &ActivityItem, is_selected: bool, show_dt: bool) -> ListItem<'static> {
    let base_style = if is_selected {
        Style::default()
            .fg(Color::Black)
            .bg(Color::LightCyan)
            .add_modifier(Modifier::BOLD)
    } else if item.is_tx() {
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD)
    } else if item.is_for_me {
        Style::default()
            .fg(Color::White)
            .bg(Color::Red)
            .add_modifier(Modifier::BOLD)
    } else if item.is_cq && !item.b4_band {
        Style::default()
            .fg(Color::LightGreen)
            .add_modifier(Modifier::BOLD)
    } else if item.is_cq && item.b4_band {
        Style::default().fg(Color::DarkGray)
    } else if item.is_dx {
        Style::default().fg(Color::Cyan)
    } else if item.b4_band {
        Style::default().fg(Color::DarkGray)
    } else {
        Style::default().fg(Color::White)
    };

    let prefix = if is_selected { "►" } else { " " };

    let line_str = match &item.kind {
        ActivityKind::Decode {
            snr,
            dt,
            low_confidence,
            ..
        } => {
            let mut extra = String::new();
            if let Some(ref cty) = item.country {
                extra.push_str(&format!("  [{cty}]"));
            }
            if item.b4_band {
                extra.push_str(" B4");
            } else if item.b4_any {
                extra.push_str(" b4*");
            }
            if *low_confidence {
                extra.push_str(" ?");
            }
            if show_dt {
                format!(
                    "{prefix}{} {:>3} {:>4.1} {:>4} {:<24}{}",
                    item.time, snr, dt, item.df, item.message, extra
                )
            } else {
                format!(
                    "{prefix}{} {:>3} {:>4} {:<22}{}",
                    item.time, snr, item.df, item.message, extra
                )
            }
        }
        ActivityKind::Tx => {
            format!(
                "{prefix}{}  TX {:>4} {}",
                item.time, item.df, item.message
            )
        }
    };

    ListItem::new(Line::from(Span::styled(line_str, base_style)))
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(" Tx1-6 & Controls ");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);

    let cols_top = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
        ])
        .split(rows[0]);
    let cols_bot = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
        ])
        .split(rows[1]);

    for idx in 0..6usize {
        let slot = (idx + 1) as u8;
        let text = app
            .status
            .tx_messages
            .get(idx)
            .map(|s| s.as_str())
            .unwrap_or("");
        let is_active = app.status.active_tx == slot;
        let style = if is_active {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        let label = format!(
            "{}[{}] {}",
            if is_active { "►" } else { " " },
            slot,
            text
        );
        let cell = if idx < 3 { cols_top[idx] } else { cols_bot[idx - 3] };
        f.render_widget(Paragraph::new(Span::styled(label, style)), cell);
    }

    // Keybind / toast row
    let hint_line = if let Some(ref toast) = app.toast {
        let style = if toast.is_error {
            Style::default()
                .fg(Color::White)
                .bg(Color::Red)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD)
        };
        Line::from(vec![
            Span::styled(format!(" {} ", toast.text), style),
            Span::raw("  "),
            Span::styled(
                "[Enter]Reply [Space/Esc]Halt [c]CQ [e]Tx [a]ClearFreq [b]Band [?]Help",
                Style::default().fg(Color::DarkGray),
            ),
        ])
    } else {
        Line::from(Span::styled(
            " [Tab/h/l]Pane [j/k]Move [Enter/DblClick]Reply [Space/Esc]HaltTx [c]CQ [e]EnableTx [t]Even/Odd [f]Hold [a]AutoDF [1-6]Tx [b]Band [w/L]Log [Q]CQOnly [B]NoB4 [/]Find [?]Help",
            Style::default().fg(Color::DarkGray),
        ))
    };

    f.render_widget(Paragraph::new(hint_line), rows[2]);
}

fn draw_modal(f: &mut Frame, app: &App, modal: &Modal) {
    match modal {
        Modal::BandPicker { selected } => {
            let area = centered_rect(42, 60, f.area());
            f.render_widget(Clear, area);
            let items: Vec<ListItem> = app
                .bands
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let style = if i == *selected {
                        Style::default()
                            .fg(Color::Black)
                            .bg(Color::Cyan)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(Color::White)
                    };
                    let freq = if b.freq > 0 {
                        format!("{:>10.4} MHz", b.freq as f64 / 1_000_000.0)
                    } else {
                        String::new()
                    };
                    ListItem::new(Line::from(Span::styled(
                        format!(" {:<8} {}", b.label, freq),
                        style,
                    )))
                })
                .collect();

            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(" Select Band (Enter=Switch, Esc=Cancel) ");
            let list = List::new(items).block(block);
            let mut st = ListState::default().with_selected(Some(*selected));
            f.render_stateful_widget(list, area, &mut st);
        }
        Modal::LogPrompt(p) => {
            let area = centered_rect(54, 34, f.area());
            f.render_widget(Clear, area);
            let freq_mhz = p.freq as f64 / 1_000_000.0;
            let lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::raw("  Call: "),
                    Span::styled(
                        &p.call,
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw("    Grid: "),
                    Span::styled(&p.grid, Style::default().fg(Color::Cyan)),
                ]),
                Line::from(format!(
                    "  Mode: {}    Freq: {:.4} MHz",
                    p.mode, freq_mhz
                )),
                Line::from(format!(
                    "  Sent: {}    Rcvd: {}",
                    p.rpt_sent, p.rpt_rcvd
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "  [Enter / y] Log QSO      [Esc / n] Cancel",
                    Style::default()
                        .fg(Color::LightGreen)
                        .add_modifier(Modifier::BOLD),
                )),
            ];
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow))
                .title(" Log QSO Confirmation ");
            f.render_widget(Paragraph::new(lines).block(block), area);
        }
        Modal::EditTx { slot, input } => {
            let area = centered_rect(56, 22, f.area());
            f.render_widget(Clear, area);
            let lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::raw("  > "),
                    Span::styled(
                        format!("{input}_"),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "  [Enter] Save    [Esc] Cancel",
                    Style::default().fg(Color::DarkGray),
                )),
            ];
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow))
                .title(format!(" Edit Tx{slot} Message "));
            f.render_widget(Paragraph::new(lines).block(block), area);
        }
        Modal::Search { input } => {
            let area = centered_rect(52, 22, f.area());
            f.render_widget(Clear, area);
            let lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::raw("  / "),
                    Span::styled(
                        format!("{input}_"),
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "  [Enter] Apply (empty clears)    [Esc] Cancel",
                    Style::default().fg(Color::DarkGray),
                )),
            ];
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(" Filter Band Activity (callsign / country / text) ");
            f.render_widget(Paragraph::new(lines).block(block), area);
        }
        Modal::Help => {
            let area = centered_rect(68, 76, f.area());
            f.render_widget(Clear, area);
            let help_lines = vec![
                Line::from(Span::styled(
                    " Navigation & Selection",
                    Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                )),
                Line::from("  Tab / h / l / ← / →   Switch between Band Activity & My Activity"),
                Line::from("  j / k / ↑ / ↓         Move cursor (auto-pauses scroll when up)"),
                Line::from("  PgUp / PgDn / g / G   Page scroll / Jump top / Jump bottom (resume follow)"),
                Line::from("  Mouse Click / DblClk  Select row / Double-click to Reply immediately"),
                Line::from(""),
                Line::from(Span::styled(
                    " QSO & Transmit Controls",
                    Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                )),
                Line::from("  Enter                 Reply to selected decoded message & Enable TX"),
                Line::from("  Shift+Enter / r       Reply with Shift modifier (follow TX freq)"),
                Line::from("  Space / Esc           Halt TX immediately"),
                Line::from("  e                     Toggle Enable TX"),
                Line::from("  c                     Call CQ (select Tx6 & Enable TX)"),
                Line::from("  1..6 / Shift+1..6     Select Tx1..Tx6 (Shift = switch immediately)"),
                Line::from("  E / C                 Edit Tx5 (Free Text) / Edit Tx6 (CQ Text)"),
                Line::from("  t                     Toggle Tx Even / Odd period"),
                Line::from("  f                     Toggle Hold Tx Freq"),
                Line::from("  a                     Auto-pick cleanest TX DF from recent activity"),
                Line::from("  [ / ]  ({ / })        Nudge TX DF by ±50 Hz (±10 Hz)"),
                Line::from("  u                     Toggle Tune"),
                Line::from("  b                     Open Band Picker"),
                Line::from("  w / L                 Log current QSO"),
                Line::from(""),
                Line::from(Span::styled(
                    " Filters & View",
                    Style::default().fg(Color::Green).add_modifier(Modifier::BOLD),
                )),
                Line::from("  Q                     Toggle CQ-Only filter in Band Activity"),
                Line::from("  B                     Toggle Hide B4 (already worked on this band)"),
                Line::from("  /                     Search filter by callsign / country / text"),
                Line::from("  x                     Clear activity windows"),
                Line::from("  ? / q / Ctrl+C        Toggle Help / Quit TUI (keeps WSJT-X running)"),
            ];
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(" FT8-TUI Help (Esc / ? to close) ");
            f.render_widget(
                Paragraph::new(help_lines)
                    .block(block)
                    .wrap(Wrap { trim: false }),
                area,
            );
        }
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}
