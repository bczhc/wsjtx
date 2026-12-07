use chrono::Utc;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState, Wrap,
};
use ratatui::Frame;

use crate::app::{ActivityItem, ActivityKind, App, Modal, Pane, TextInput};
use crate::logbook::{azimuth_arrow, parse_frequency_input};

pub fn draw(f: &mut Frame, app: &mut App) {
    app.clamp_cursors();

    let show_serial_err = !app.status.tx_serial_error.is_empty();
    let show_search_bar = app.search_focused || !app.search_query.is_empty();

    let mut constraints = vec![Constraint::Length(4)];
    if show_serial_err {
        constraints.push(Constraint::Length(1));
    }
    if show_search_bar {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Min(10));
    constraints.push(Constraint::Length(5));

    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(f.area());

    let mut idx = 0usize;
    draw_header(f, app, root[idx]);
    idx += 1;
    if show_serial_err {
        let err_line = Line::from(Span::styled(
            format!(" ✖ SERIAL TX ERROR: {} ", app.status.tx_serial_error),
            Style::default()
                .fg(Color::White)
                .bg(Color::Red)
                .add_modifier(Modifier::BOLD),
        ));
        f.render_widget(
            Paragraph::new(err_line).style(Style::default().bg(Color::Red)),
            root[idx],
        );
        idx += 1;
    }
    if show_search_bar {
        draw_global_search_bar(f, app, root[idx]);
        idx += 1;
    }
    draw_panes(f, app, root[idx]);
    draw_footer(f, app, root[idx + 1]);

    if let Some(mut modal) = app.modal.take() {
        draw_modal(f, app, &mut modal);
        app.modal = Some(modal);
    }
}

fn draw_global_search_bar(f: &mut Frame, app: &App, area: Rect) {
    let bar_line = if app.search_focused {
        Line::from(vec![
            Span::styled(
                " / FILTER ALL ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {}_ ", app.search_query),
                Style::default()
                    .fg(Color::Yellow)
                    .bg(Color::Rgb(35, 42, 56))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "   [Enter]Done (keep filter)   [Ctrl+/]Clear ",
                Style::default()
                    .fg(Color::Gray)
                    .bg(Color::Rgb(35, 42, 56)),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled(
                " / FILTERING ALL ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {} ", app.search_query),
                Style::default()
                    .fg(Color::Cyan)
                    .bg(Color::Rgb(28, 34, 44))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "   [/]Edit   [Ctrl+/]Clear ",
                Style::default()
                    .fg(Color::Gray)
                    .bg(Color::Rgb(28, 34, 44)),
            ),
        ])
    };
    let bg_style = Style::default().bg(if app.search_focused {
        Color::Rgb(35, 42, 56)
    } else {
        Color::Rgb(28, 34, 44)
    });
    f.render_widget(Paragraph::new(bar_line).style(bg_style), area);
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let now = Utc::now();
    let tr = app.status.tr_period.max(1) as i64;
    let total_secs = now.timestamp();
    let in_slot = (total_secs % tr) as usize;
    let slot_even = ((total_secs / tr) % 2) == 0;

    let bar_width = 12usize;
    let filled = ((in_slot + 1) * bar_width / tr as usize).min(bar_width);
    let progress_bar = format!("{}{}", "█".repeat(filled), "░".repeat(bar_width - filled));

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
            app.effective_mode().to_string(),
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
        if !app.status.tx_serial_device.is_empty() {
            let ok = app.status.tx_serial_error.is_empty();
            line2.push(Span::raw(" "));
            line2.push(Span::styled(
                format!(
                    " SER:{} ",
                    app.status
                        .tx_serial_device
                        .rsplit('/')
                        .next()
                        .unwrap_or(&app.status.tx_serial_device)
                ),
                if ok {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Green)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(Color::White)
                        .bg(Color::Red)
                        .add_modifier(Modifier::BOLD)
                },
            ));
        }
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(Span::styled(
            format!(
                " FT8-TUI  BW:{}..{}Hz  FT8 QSOs:{} (All:{} · {} logs) ",
                app.status.decode_freq_low,
                app.status.decode_freq_high,
                app.logbook.ft8_qso_count,
                app.logbook.total_adif_records,
                app.logbook.loaded_adif_paths.len(),
            ),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));

    let para = Paragraph::new(vec![Line::from(line1), Line::from(line2)]).block(block);
    f.render_widget(para, area);
}

fn draw_panes(f: &mut Frame, app: &mut App, area: Rect) {
    app.panes_area = area;
    let left_pct = app.left_pct.clamp(20, 78);
    let right_pct = 100 - left_pct;
    let top_pct = app.right_top_pct.clamp(20, 80);
    let bot_pct = 100 - top_pct;

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(left_pct),
            Constraint::Percentage(right_pct),
        ])
        .split(area);

    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(top_pct),
            Constraint::Percentage(bot_pct),
        ])
        .split(cols[1]);

    app.right_col_x = cols[1].x;
    app.right_split_y = right_rows[1].y;

    draw_band_activity(f, app, cols[0]);
    draw_new_cq(f, app, right_rows[0]);
    draw_my_activity(f, app, right_rows[1]);
}

enum BandDisplayRow {
    Separator(String),
    Item { vis_idx: usize, real_idx: usize },
}

fn format_batch_time(raw: &str) -> String {
    if raw.len() == 6 {
        format!("{}:{}:{}", &raw[0..2], &raw[2..4], &raw[4..6])
    } else if raw.len() == 4 {
        format!("{}:{}", &raw[0..2], &raw[2..4])
    } else {
        raw.to_string()
    }
}

fn draw_band_activity(f: &mut Frame, app: &mut App, area: Rect) {
    let active = app.active_pane == Pane::BandActivity;
    let indices = app.filtered_band_indices();
    let total_items = indices.len();

    let title = format!(
        " Band Activity ({}){} ",
        total_items,
        if !app.band_follow && total_items > 0 {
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

    // Build display rows with a horizontal separator between each 15-second decode batch
    let mut display_rows: Vec<BandDisplayRow> = Vec::with_capacity(total_items + 32);
    let mut selected_display_row: Option<usize> = None;
    let selected_vis = if total_items == 0 {
        None
    } else {
        Some(app.band_cursor.min(total_items - 1))
    };

    let mut prev_time: Option<&str> = None;
    for (vis_idx, &real_idx) in indices.iter().enumerate() {
        let item = &app.band_activity[real_idx];
        if let Some(pt) = prev_time {
            if pt != item.time.as_str() {
                display_rows.push(BandDisplayRow::Separator(item.time.clone()));
            }
        }
        prev_time = Some(item.time.as_str());
        if selected_vis == Some(vis_idx) {
            selected_display_row = Some(display_rows.len());
        }
        display_rows.push(BandDisplayRow::Item { vis_idx, real_idx });
    }

    let total_rows = display_rows.len();
    let visible_rows = inner.height as usize;
    let offset = compute_scroll_offset(
        total_rows,
        selected_display_row,
        app.band_scroll_offset,
        visible_rows,
    );
    app.band_scroll_offset = offset;

    // Record screen-row -> filtered item index map for accurate mouse clicks
    app.band_visible_rows.clear();
    for row_idx in offset..(offset + visible_rows).min(total_rows) {
        match display_rows[row_idx] {
            BandDisplayRow::Item { vis_idx, .. } => app.band_visible_rows.push(Some(vis_idx)),
            BandDisplayRow::Separator(_) => app.band_visible_rows.push(None),
        }
    }

    let sep_width = inner.width.saturating_sub(14) as usize;
    let left_dash = "─".repeat(sep_width.min(6));
    let right_dash = "─".repeat(sep_width.saturating_sub(left_dash.chars().count()).min(40));

    let items: Vec<ListItem> = display_rows
        .iter()
        .map(|row| match row {
            BandDisplayRow::Separator(ts) => {
                let label = format!(" {left_dash} {} {right_dash}", format_batch_time(ts));
                ListItem::new(Line::from(Span::styled(
                    label,
                    Style::default().fg(Color::DarkGray),
                )))
            }
            BandDisplayRow::Item { vis_idx, real_idx } => {
                let item = &app.band_activity[*real_idx];
                let is_sel = active && !app.search_focused && selected_vis == Some(*vis_idx);
                render_activity_item(item, is_sel, true, false)
            }
        })
        .collect();

    let list = List::new(items).block(block);
    let mut state = ListState::default()
        .with_selected(selected_display_row)
        .with_offset(offset);
    f.render_stateful_widget(list, area, &mut state);
}

fn format_age(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m{:02}s", secs / 60, secs % 60)
    }
}

fn draw_new_cq(f: &mut Frame, app: &mut App, area: Rect) {
    let active = app.active_pane == Pane::NewCq;
    let indices = app.filtered_new_cq_indices();
    let total = indices.len();

    let band_label = if app.status.band.is_empty() {
        "--"
    } else {
        &app.status.band
    };
    let title = format!(
        " Call Roster · New CQ [{band_label} {}] ({total}) ",
        app.effective_mode(),
    );

    let block = Block::default()
        .borders(Borders::ALL)
        .title(Span::styled(
            title,
            Style::default()
                .fg(if active { Color::LightGreen } else { Color::Green })
                .add_modifier(if active {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ))
        .border_style(Style::default().fg(if active {
            Color::LightGreen
        } else {
            Color::DarkGray
        }));

    let inner = block.inner(area);
    // Data rows start 1 line below the table header row
    app.cq_list_area = Rect {
        x: inner.x,
        y: inner.y.saturating_add(1),
        width: inner.width,
        height: inner.height.saturating_sub(1),
    };

    let visible_rows = app.cq_list_area.height as usize;
    let selected = if total == 0 {
        None
    } else {
        Some(app.cq_cursor.min(total - 1))
    };

    let offset = compute_scroll_offset(total, selected, app.cq_scroll_offset, visible_rows);
    app.cq_scroll_offset = offset;

    let header_style = Style::default()
        .fg(Color::White)
        .bg(Color::Rgb(35, 38, 46))
        .add_modifier(Modifier::BOLD);

    let header = Row::new(vec![
        Cell::from("Callsign"),
        Cell::from("Calling"),
        Cell::from("Grid"),
        Cell::from("DXCC"),
        Cell::from("  dB"),
        Cell::from("Dist(km)"),
        Cell::from("Azim"),
        Cell::from(" Age ▲"),
    ])
    .style(header_style);

    let rows: Vec<Row> = indices
        .iter()
        .enumerate()
        .map(|(vis_idx, &real_idx)| {
            let item = &app.new_cq[real_idx];
            let is_sel = active && !app.search_focused && selected == Some(vis_idx);
            let call_text = format!(
                "{}{}",
                if is_sel { "►" } else { " " },
                item.tx_call.as_deref().unwrap_or("---")
            );
            let calling_text = item.calling.clone();
            let grid_text = item
                .grid
                .as_deref()
                .map(|g| format!(" {g} "))
                .unwrap_or_else(|| "  --  ".to_string());
            let dxcc_text = item
                .country
                .as_deref()
                .map(|c| format!(" {c}"))
                .unwrap_or_else(|| " ---".to_string());
            let db_text = format!("{:>4}", item.snr());
            let dist_text = item
                .dist_km
                .map(|d| format!("{d:>7}"))
                .unwrap_or_else(|| "     --".to_string());
            let azim_text = item
                .azimuth
                .map(|a| format!("{a:>3}° {}", azimuth_arrow(a)))
                .unwrap_or_else(|| "   --".to_string());
            let age = item.age_secs();
            let age_text = format!("{:>6}", format_age(age));

            let row_bg = if is_sel {
                Some(Color::Rgb(36, 54, 44))
            } else {
                None
            };
            let with_bg = |mut st: Style| {
                if let Some(bg) = row_bg {
                    st = st.bg(bg);
                }
                st
            };

            let grid_style = if item.grid.is_some() && item.is_new_grid {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                with_bg(Style::default().fg(Color::Cyan))
            };
            let dxcc_style = if item.country.is_some() && item.is_new_dxcc {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Rgb(215, 135, 0))
                    .add_modifier(Modifier::BOLD)
            } else {
                with_bg(Style::default().fg(Color::Rgb(255, 175, 0)))
            };
            let age_style = with_bg(if age <= 15 {
                Style::default()
                    .fg(Color::LightGreen)
                    .add_modifier(Modifier::BOLD)
            } else if age <= 45 {
                Style::default().fg(Color::White)
            } else {
                Style::default().fg(if is_sel { Color::Gray } else { Color::DarkGray })
            });

            let call_cell = if is_sel {
                Cell::from(Line::from(vec![
                    Span::styled(
                        "►",
                        Style::default()
                            .fg(Color::LightGreen)
                            .bg(Color::Rgb(36, 54, 44))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        item.tx_call.as_deref().unwrap_or("---").to_string(),
                        with_bg(
                            Style::default()
                                .fg(Color::Yellow)
                                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                        ),
                    ),
                ]))
            } else {
                Cell::from(call_text).style(
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )
            };

            let mut row = Row::new(vec![
                call_cell,
                Cell::from(calling_text).style(with_bg(Style::default().fg(Color::LightGreen))),
                Cell::from(grid_text).style(grid_style),
                Cell::from(dxcc_text).style(dxcc_style),
                Cell::from(db_text).style(with_bg(
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                )),
                Cell::from(dist_text).style(with_bg(Style::default().fg(Color::Cyan))),
                Cell::from(azim_text).style(with_bg(Style::default().fg(Color::Yellow))),
                Cell::from(age_text).style(age_style),
            ]);
            if let Some(bg) = row_bg {
                row = row.style(Style::default().bg(bg));
            }
            row
        })
        .collect();

    let widths = [
        Constraint::Length(11), // Callsign
        Constraint::Length(7),  // Calling
        Constraint::Length(6),  // Grid
        Constraint::Min(11),    // DXCC
        Constraint::Length(4),  // dB
        Constraint::Length(8),  // Dist(km)
        Constraint::Length(7),  // Azim
        Constraint::Length(6),  // Age ▲
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .column_spacing(1)
        .block(block);
    let mut state = TableState::default()
        .with_selected(selected)
        .with_offset(offset);
    f.render_stateful_widget(table, area, &mut state);
}

fn draw_my_activity(f: &mut Frame, app: &mut App, area: Rect) {
    let active = app.active_pane == Pane::MyActivity;
    let indices = app.filtered_my_indices();
    let total = indices.len();

    let title = format!(" My Activity ({total}) ");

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

    let items: Vec<ListItem> = indices
        .iter()
        .enumerate()
        .map(|(vis_idx, &real_idx)| {
            let item = &app.my_activity[real_idx];
            let is_sel = active && !app.search_focused && selected == Some(vis_idx);
            render_activity_item(item, is_sel, false, false)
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

fn render_activity_item(
    item: &ActivityItem,
    is_selected: bool,
    show_dt: bool,
    _is_new_cq_pane: bool,
) -> ListItem<'static> {
    let sel_bg = Color::Rgb(42, 54, 72);

    // Preserve semantic colors even when selected!
    let text_style = if item.is_tx() {
        let mut s = Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD);
        if is_selected {
            s = s.bg(sel_bg).add_modifier(Modifier::UNDERLINED);
        }
        s
    } else if item.is_for_me {
        let mut s = Style::default()
            .fg(Color::White)
            .bg(if is_selected {
                Color::Rgb(185, 32, 42)
            } else {
                Color::Red
            })
            .add_modifier(Modifier::BOLD);
        if is_selected {
            s = s.add_modifier(Modifier::UNDERLINED);
        }
        s
    } else if item.is_cq && !item.b4_band_mode {
        let mut s = Style::default()
            .fg(Color::LightGreen)
            .add_modifier(Modifier::BOLD);
        if is_selected {
            s = s.bg(sel_bg);
        }
        s
    } else if item.is_dx {
        let mut s = Style::default().fg(Color::Cyan);
        if is_selected {
            s = s.bg(sel_bg).add_modifier(Modifier::BOLD);
        }
        s
    } else if item.b4_band_mode {
        let mut s = Style::default().fg(if is_selected {
            Color::Gray
        } else {
            Color::DarkGray
        });
        if is_selected {
            s = s.bg(sel_bg);
        }
        s
    } else {
        let mut s = Style::default().fg(Color::White);
        if is_selected {
            s = s.bg(sel_bg).add_modifier(Modifier::BOLD);
        }
        s
    };

    let body_str = match &item.kind {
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
            if item.b4_band_mode {
                extra.push_str(" B4");
            } else if item.b4_any {
                extra.push_str(" b4*");
            }
            if *low_confidence {
                extra.push_str(" ?");
            }
            if show_dt {
                format!(
                    "{} {:>3} {:>4.1} {:>4} {:<22}{}",
                    item.time, snr, dt, item.df, item.message, extra
                )
            } else {
                format!(
                    "{} {:>3} {:>4} {:<21}{}",
                    item.time, snr, item.df, item.message, extra
                )
            }
        }
        ActivityKind::Tx => {
            format!("{}  TX {:>4} {}", item.time, item.df, item.message)
        }
    };

    let prefix_span = if is_selected {
        Span::styled(
            "►",
            Style::default()
                .fg(Color::LightCyan)
                .bg(if item.is_for_me {
                    Color::Rgb(185, 32, 42)
                } else {
                    sel_bg
                })
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(" ", text_style)
    };

    let mut list_item = ListItem::new(Line::from(vec![
        prefix_span,
        Span::styled(body_str, text_style),
    ]));
    if is_selected && !item.is_for_me {
        list_item = list_item.style(Style::default().bg(sel_bg));
    }
    list_item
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
                "[h/l]L/R [Tab]Right↕ [Enter]Reply [Space]Halt [b]Freq [A]ADIF [x/X]Clr [?]Help",
                Style::default().fg(Color::DarkGray),
            ),
        ])
    } else {
        Line::from(Span::styled(
            " [h/l]L/R [Tab]Right↕ [j/k]Move [Enter]Reply [Space]Halt [c]CQ [e]Tx [b]Freq [v]AllLogs [A]ADIF [x/X]Clr [w]Log [?]Help",
            Style::default().fg(Color::DarkGray),
        ))
    };

    f.render_widget(Paragraph::new(hint_line), rows[2]);
}

fn render_text_input_spans(input: &TextInput, active: bool) -> Vec<Span<'static>> {
    if !active {
        let shown = if input.text.is_empty() {
            " (empty) ".to_string()
        } else {
            format!(" {} ", input.text)
        };
        return vec![Span::styled(shown, Style::default().fg(Color::White))];
    }
    let (before, cur, after) = input.split_at_cursor();
    let base_style = Style::default()
        .fg(Color::Yellow)
        .bg(Color::Rgb(42, 54, 72))
        .add_modifier(Modifier::BOLD);
    let cursor_style = Style::default()
        .fg(Color::Black)
        .bg(Color::Yellow)
        .add_modifier(Modifier::BOLD);
    vec![
        Span::styled(format!(" {before}"), base_style),
        Span::styled(cur, cursor_style),
        Span::styled(format!("{after} "), base_style),
    ]
}

fn draw_modal(f: &mut Frame, app: &App, modal: &mut Modal) {
    match modal {
        Modal::BandPicker {
            selected,
            freq_input,
        } => {
            let area = centered_rect(50, 68, f.area());
            f.render_widget(Clear, area);

            let outer = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(" Band / Manual Freq (Enter=QSY, q=Close) ");
            let inner = outer.inner(area);
            f.render_widget(outer, area);

            let parts = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(3), Constraint::Min(4)])
                .split(inner);

            // Manual frequency input bar
            let preview_span = if freq_input.is_empty() {
                Span::styled(
                    " (e.g. 14.074 / 7074 / 14074000)",
                    Style::default().fg(Color::DarkGray),
                )
            } else if let Some(hz) = parse_frequency_input(freq_input) {
                Span::styled(
                    format!("  -> {:.4} MHz", hz as f64 / 1_000_000.0),
                    Style::default()
                        .fg(Color::LightGreen)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled("  (invalid freq)", Style::default().fg(Color::Red))
            };

            let input_line = Line::from(vec![
                Span::styled(" Freq: ", Style::default().fg(Color::Cyan)),
                Span::styled(
                    format!("{freq_input}_"),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                preview_span,
            ]);
            let input_block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(if freq_input.is_empty() {
                    Color::DarkGray
                } else {
                    Color::Yellow
                }))
                .title(" Manual Freq ");
            f.render_widget(Paragraph::new(input_line).block(input_block), parts[0]);

            // Preset bands list
            let items: Vec<ListItem> = app
                .bands
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let style = if freq_input.is_empty() && i == *selected {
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

            let list_block = Block::default()
                .borders(Borders::TOP)
                .border_style(Style::default().fg(Color::DarkGray))
                .title(" Preset Bands ");
            let list = List::new(items).block(list_block);
            let mut st = ListState::default().with_selected(if app.bands.is_empty() {
                None
            } else {
                Some((*selected).min(app.bands.len() - 1))
            });
            f.render_stateful_widget(list, parts[1], &mut st);
        }
        Modal::LogPrompt(form) => {
            // Place Log QSO on the left side so My Activity (bottom-right) stays completely visible!
            let area = left_pane_popup_rect(app, f.area(), 56, 13);
            f.render_widget(Clear, area);
            let freq_mhz = form.freq as f64 / 1_000_000.0;

            let render_field = |idx: usize, label: &str, value: &TextInput| {
                let active = form.field == idx;
                let marker = if active { "► " } else { "  " };
                let label_style = if active {
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Gray)
                };
                let mut spans = vec![
                    Span::styled(marker, label_style),
                    Span::styled(format!("{label:<10}"), label_style),
                ];
                spans.extend(render_text_input_spans(value, active));
                Line::from(spans)
            };

            let lines = vec![
                Line::from(Span::styled(
                    format!("  Mode: {}    Freq: {:.4} MHz", form.mode, freq_mhz),
                    Style::default().fg(Color::DarkGray),
                )),
                Line::from(""),
                render_field(0, "Call:", &form.call),
                render_field(1, "Grid:", &form.grid),
                render_field(2, "Sent:", &form.rpt_sent),
                render_field(3, "Rcvd:", &form.rpt_rcvd),
                render_field(4, "Pwr:", &form.tx_power),
                render_field(5, "Comments:", &form.comments),
                Line::from(""),
                Line::from(Span::styled(
                    "  [Tab/↑↓]Field  [Ctrl+U]Clear  [Enter]Log QSO  [Ctrl+Q/Esc]Cancel",
                    Style::default()
                        .fg(Color::LightGreen)
                        .add_modifier(Modifier::BOLD),
                )),
            ];
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow))
                .title(" Log QSO (Editable) ");
            f.render_widget(Paragraph::new(lines).block(block), area);
        }
        Modal::Logbook(state) => {
            draw_logbook_modal(f, state);
        }
        Modal::EditTx { slot, input } => {
            let area = centered_rect(58, 22, f.area());
            f.render_widget(Clear, area);
            let mut input_spans = vec![Span::raw("  > ")];
            input_spans.extend(render_text_input_spans(input, true));
            let lines = vec![
                Line::from(""),
                Line::from(input_spans),
                Line::from(""),
                Line::from(Span::styled(
                    "  [←/→  Ctrl+←/→  Home/End  Ctrl+U/W]Edit  [Enter]Save  [Ctrl+Q/Esc]Cancel",
                    Style::default().fg(Color::DarkGray),
                )),
            ];
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow))
                .title(format!(" Edit Tx{slot} Message "));
            f.render_widget(Paragraph::new(lines).block(block), area);
        }
        Modal::AddAdif { input } => {
            let area = centered_rect(66, 46, f.area());
            f.render_widget(Clear, area);
            let mut lines = vec![
                Line::from(Span::styled(
                    format!(
                        "  Loaded ADIF logs ({} files · FT8 QSOs: {} · All: {}):",
                        app.logbook.loaded_adif_paths.len(),
                        app.logbook.ft8_qso_count,
                        app.logbook.total_adif_records
                    ),
                    Style::default().fg(Color::Cyan),
                )),
            ];
            for p in app.logbook.loaded_adif_paths.iter().take(6) {
                lines.push(Line::from(Span::styled(
                    format!("   • {}", p.display()),
                    Style::default().fg(Color::Gray),
                )));
            }
            lines.push(Line::from(""));
            let mut path_spans = vec![Span::raw("  Path: ")];
            path_spans.extend(render_text_input_spans(input, true));
            lines.push(Line::from(path_spans));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "  [Enter] Load extra ADIF file (supports ~/)    [Ctrl+Q / Esc] Cancel",
                Style::default().fg(Color::DarkGray),
            )));

            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::LightGreen))
                .title(" Add Extra ADIF Log ");
            f.render_widget(
                Paragraph::new(lines)
                    .block(block)
                    .wrap(Wrap { trim: false }),
                area,
            );
        }
        Modal::Help => {
            let area = centered_rect(76, 86, f.area());
            f.render_widget(Clear, area);
            let help_lines = vec![
                Line::from(Span::styled(
                    " Navigation",
                    Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                )),
                Line::from("  h / l (← / →)         Switch Left (Band) <-> Right pane"),
                Line::from("  Tab                   Toggle Right Top (New CQ) <-> Right Bottom (My Activity)"),
                Line::from("  < / >  (- / +)  0     Resize Left/Right  |  Resize Right Top/Bottom  |  Reset (or drag border)"),
                Line::from("  j / k / Ctrl+U / Ctrl+D   Move / Half-page scroll   |   g / G : Top / Bottom"),
                Line::from("  Click / Double-Click  Select row    |   Double-click to Reply"),
                Line::from(Span::styled(
                    " QSO & Transmit",
                    Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                )),
                Line::from("  Enter                 Reply & force TX DF to target (keeps Rx DF)"),
                Line::from("  R                     Reply keeping TX DF if Hold TX Freq is ON"),
                Line::from("  Space / Esc           Halt TX immediately   |   e : Toggle Enable TX"),
                Line::from("  c                     Call CQ (Tx6)         |   t : Even/Odd   |  f : Hold TX"),
                Line::from("  1..6 / Shift+1..6     Select Tx1..Tx6       |   E / C : Edit Tx5 / Tx6"),
                Line::from("  a                     Auto clear TX DF      |   [ / ] (±50Hz)  { / } (±10Hz)"),
                Line::from("  b                     Band Picker & Manual Frequency   |   u : Tune"),
                Line::from("  w / L                 Log current QSO (no Qt popup while TUI connected)"),
                Line::from(Span::styled(
                    " Clear, Logs & Filters",
                    Style::default().fg(Color::Green).add_modifier(Modifier::BOLD),
                )),
                Line::from("  x                     Clear ONLY the currently focused pane"),
                Line::from("  X                     Clear ALL panes (Band + New CQ + My Activity)"),
                Line::from("  v / o                 Open All Logs Viewer & QSO Editor (edit/delete ADIF)"),
                Line::from("  A                     Add extra ADIF log file (updates B4 & New CQ)"),
                Line::from("  Q / B                 CQ-Only  |  Hide B4 (same band+mode)"),
                Line::from("  /  /  Ctrl+/          Live filter ALL 3 panes (Enter=exit)  |  Clear"),
                Line::from("  q                     Close popup (or Quit TUI when no popup is open)"),
            ];
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(" FT8-TUI Help (q / ? to close) ");
            f.render_widget(
                Paragraph::new(help_lines)
                    .block(block)
                    .wrap(Wrap { trim: false }),
                area,
            );
        }
    }
}

fn draw_logbook_modal(f: &mut Frame, state: &mut crate::app::LogbookViewState) {
    let area = centered_rect(94, 88, f.area());
    f.render_widget(Clear, area);

    let indices = state.filtered_indices();
    let total = indices.len();
    let all_total = state.entries.len();

    let title = format!(
        " Logbook Viewer & Editor ({}/{} QSOs · {} files)  [Enter/e]Edit [d]Del [/]Find [Ctrl+/]Clr [q]Close ",
        total,
        all_total,
        state.docs.len()
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(Span::styled(
            title,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let show_bar = state.search_focused || !state.search.is_empty() || state.confirm_delete;
    let (bar_area, table_area) = if show_bar && inner.height >= 4 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(3)])
            .split(inner);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, inner)
    };

    if let Some(bar) = bar_area {
        let line = if state.confirm_delete {
            let who = state
                .selected_entry()
                .map(|e| format!("{} ({} {})", e.call, e.date, e.time))
                .unwrap_or_default();
            Line::from(Span::styled(
                format!(" DELETE {who}?  Press [y] to confirm, any other key to cancel "),
                Style::default()
                    .fg(Color::White)
                    .bg(Color::Red)
                    .add_modifier(Modifier::BOLD),
            ))
        } else if state.search_focused {
            Line::from(vec![
                Span::styled(
                    " / ",
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" {}_   [Enter]Done  [Ctrl+/]Clear ", state.search),
                    Style::default()
                        .fg(Color::Yellow)
                        .bg(Color::Rgb(35, 42, 56))
                        .add_modifier(Modifier::BOLD),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled(
                    " / ",
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" {}   [/]Edit  [Ctrl+/]Clear ", state.search),
                    Style::default()
                        .fg(Color::Cyan)
                        .bg(Color::Rgb(28, 34, 44)),
                ),
            ])
        };
        f.render_widget(Paragraph::new(line), bar);
    }

    let selected = if total == 0 {
        None
    } else {
        Some(state.selected.min(total - 1))
    };
    let visible_rows = table_area.height.saturating_sub(1) as usize;
    let offset = compute_scroll_offset(total, selected, state.scroll_offset, visible_rows);
    state.scroll_offset = offset;

    let header = Row::new(vec![
        Cell::from("Date"),
        Cell::from("Time"),
        Cell::from("Call"),
        Cell::from("Grid"),
        Cell::from("Band"),
        Cell::from("Mode"),
        Cell::from("Sent"),
        Cell::from("Rcvd"),
        Cell::from("Pwr"),
        Cell::from("Comment"),
    ])
    .style(
        Style::default()
            .fg(Color::White)
            .bg(Color::Rgb(35, 38, 46))
            .add_modifier(Modifier::BOLD),
    );

    let sel_bg = Color::Rgb(42, 54, 72);
    let rows: Vec<Row> = indices
        .iter()
        .enumerate()
        .map(|(vis_idx, &real_idx)| {
            let e = &state.entries[real_idx];
            let is_sel = selected == Some(vis_idx);
            let date_disp = if e.date.len() == 8 {
                format!("{}-{}-{}", &e.date[0..4], &e.date[4..6], &e.date[6..8])
            } else {
                e.date.clone()
            };
            let time_disp = if e.time.len() >= 4 {
                format!("{}:{}", &e.time[0..2], &e.time[2..4])
            } else {
                e.time.clone()
            };
            let call_disp = format!("{}{}", if is_sel { "►" } else { " " }, e.call);

            let mut row = Row::new(vec![
                Cell::from(date_disp).style(Style::default().fg(Color::Gray)),
                Cell::from(time_disp).style(Style::default().fg(Color::Gray)),
                Cell::from(call_disp).style(
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Cell::from(e.grid.clone()).style(Style::default().fg(Color::Cyan)),
                Cell::from(e.band.clone()).style(Style::default().fg(Color::LightGreen)),
                Cell::from(e.mode.clone()).style(Style::default().fg(Color::Magenta)),
                Cell::from(e.rst_sent.clone()).style(Style::default().fg(Color::White)),
                Cell::from(e.rst_rcvd.clone()).style(Style::default().fg(Color::White)),
                Cell::from(e.tx_pwr.clone()).style(Style::default().fg(Color::LightCyan)),
                Cell::from(e.comment.clone()).style(Style::default().fg(Color::Gray)),
            ]);
            if is_sel {
                row = row.style(Style::default().bg(sel_bg).add_modifier(Modifier::BOLD));
            }
            row
        })
        .collect();

    let widths = [
        Constraint::Length(10), // Date
        Constraint::Length(5),  // Time
        Constraint::Length(12), // Call
        Constraint::Length(6),  // Grid
        Constraint::Length(5),  // Band
        Constraint::Length(5),  // Mode
        Constraint::Length(5),  // Sent
        Constraint::Length(5),  // Rcvd
        Constraint::Length(5),  // Pwr
        Constraint::Min(10),    // Comment
    ];

    let table = Table::new(rows, widths).header(header).column_spacing(1);
    let mut tstate = TableState::default()
        .with_selected(selected)
        .with_offset(offset);
    f.render_stateful_widget(table, table_area, &mut tstate);

    // Overlay QSO Editor popup when editing a record
    if let Some(ref form) = state.editing {
        let edit_area = centered_rect(60, 74, area);
        f.render_widget(Clear, edit_area);

        let render_field = |idx: usize, label: &str, value: &TextInput| {
            let active = form.field == idx;
            let marker = if active { "► " } else { "  " };
            let label_style = if active {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Gray)
            };
            let mut spans = vec![
                Span::styled(marker, label_style),
                Span::styled(format!("{label:<10}"), label_style),
            ];
            spans.extend(render_text_input_spans(value, active));
            Line::from(spans)
        };

        let lines = vec![
            Line::from(Span::styled(
                format!("  File: {}", form.file_name),
                Style::default().fg(Color::DarkGray),
            )),
            Line::from(""),
            render_field(0, "Call:", &form.call),
            render_field(1, "Grid:", &form.grid),
            render_field(2, "Band:", &form.band),
            render_field(3, "Mode:", &form.mode),
            render_field(4, "Freq:", &form.freq),
            render_field(5, "Sent:", &form.rst_sent),
            render_field(6, "Rcvd:", &form.rst_rcvd),
            render_field(7, "Pwr:", &form.tx_pwr),
            render_field(8, "Date:", &form.date),
            render_field(9, "Time:", &form.time),
            render_field(10, "Comment:", &form.comment),
            Line::from(""),
            Line::from(Span::styled(
                "  [Tab/↑↓]Field  [Ctrl+U]Clear  [Enter]Save ADIF  [Ctrl+Q/Esc]Cancel",
                Style::default()
                    .fg(Color::LightGreen)
                    .add_modifier(Modifier::BOLD),
            )),
        ];
        let edit_block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Yellow))
            .title(" Edit ADIF QSO Record ");
        f.render_widget(Paragraph::new(lines).block(edit_block), edit_area);
    }
}

fn left_pane_popup_rect(app: &App, full: Rect, desired_w: u16, desired_h: u16) -> Rect {
    // Keep completely to the left of right_col_x when there's room, so My Activity is never covered
    let max_left_w = if app.right_col_x > full.x + 36 {
        app.right_col_x.saturating_sub(full.x + 2)
    } else {
        full.width.saturating_sub(4)
    };
    let w = desired_w.min(max_left_w).max(34).min(full.width);
    let h = desired_h.min(full.height.saturating_sub(4)).max(11);
    let x = full.x + 1 + max_left_w.saturating_sub(w) / 2;
    let y = full.y + full.height.saturating_sub(h) / 2;
    Rect {
        x: x.min(full.x + full.width.saturating_sub(w)),
        y,
        width: w,
        height: h,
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
