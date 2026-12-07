mod adif_store;
mod app;
mod client;
mod logbook;
mod protocol;
mod ui;

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use crossterm::event::{
    DisableMouseCapture, EnableMouseCapture, Event, EventStream, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use futures::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use tokio::sync::mpsc;

use crate::app::{App, EditRecordForm, LogForm, Modal, TextInput};
use crate::protocol::ClientCommand;

#[derive(Parser, Debug)]
#[command(name = "ft8-tui", about = "Minimal keyboard-first FT8 TUI for WSJT-X")]
struct Args {
    /// Path to WSJT-X ControlServer Unix domain socket
    #[arg(short, long, env = "WSJTX_CTL_SOCKET", default_value = "/tmp/wsjtx-ctl.sock")]
    socket: PathBuf,

    /// Optional explicit path to primary wsjtx_log.adi
    #[arg(long)]
    log_path: Option<PathBuf>,

    /// Additional ADIF log files to merge for B4 / New CQ filtering (repeatable)
    #[arg(short = 'e', long = "extra-log", env = "FT8_TUI_EXTRA_LOGS", value_delimiter = ':')]
    extra_logs: Vec<PathBuf>,

    /// Optional explicit path to cty.dat
    #[arg(long)]
    cty_path: Option<PathBuf>,

    /// Optional serial device (e.g. /dev/ttyACM0) for external TX/RX switch ('1'->'ACK 1', '0'->'ACK 0')
    #[arg(long = "tx-serial", env = "WSJTX_TX_SERIAL")]
    tx_serial: Option<String>,

    /// Baud rate for --tx-serial
    #[arg(long = "tx-serial-baud", env = "WSJTX_TX_SERIAL_BAUD", default_value_t = 115200)]
    tx_serial_baud: u32,
}

fn setup_terminal() -> Result<Terminal<CrosstermBackend<io::Stdout>>> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let terminal = Terminal::new(backend)?;
    Ok(terminal)
}

fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let orig_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        orig_hook(info);
    }));

    let mut terminal = setup_terminal()?;
    let res = run_app(&mut terminal, args).await;
    restore_terminal();
    res
}

async fn run_app(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>, args: Args) -> Result<()> {
    let (event_tx, mut event_rx) = mpsc::unbounded_channel();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();

    client::spawn_client(args.socket, event_tx, cmd_rx);

    let mut app = App::new(
        cmd_tx,
        args.log_path,
        args.extra_logs,
        args.cty_path,
        args.tx_serial,
        args.tx_serial_baud,
    );
    let mut term_events = EventStream::new();
    let mut tick_interval = tokio::time::interval(Duration::from_millis(120));

    loop {
        terminal.draw(|f| ui::draw(f, &mut app))?;

        if app.should_quit {
            break;
        }

        tokio::select! {
            _ = tick_interval.tick() => {
                app.tick();
            }
            Some(client_ev) = event_rx.recv() => {
                app.handle_client_event(client_ev);
            }
            maybe_term = term_events.next() => {
                match maybe_term {
                    Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Press => {
                        handle_key(&mut app, key);
                    }
                    Some(Ok(Event::Mouse(mouse))) => {
                        match mouse.kind {
                            MouseEventKind::Down(MouseButton::Left) => {
                                app.handle_mouse_click(mouse.column, mouse.row);
                            }
                            MouseEventKind::Drag(MouseButton::Left) => {
                                app.handle_mouse_drag(mouse.column, mouse.row);
                            }
                            MouseEventKind::Up(MouseButton::Left) => {
                                app.handle_mouse_up();
                            }
                            MouseEventKind::ScrollUp => {
                                app.handle_mouse_scroll(mouse.column, mouse.row, -3);
                            }
                            MouseEventKind::ScrollDown => {
                                app.handle_mouse_scroll(mouse.column, mouse.row, 3);
                            }
                            _ => {}
                        }
                    }
                    Some(Ok(Event::Resize(_, _))) => {}
                    Some(Err(_)) | None => break,
                    _ => {}
                }
            }
        }
    }

    Ok(())
}

fn is_ctrl_slash(key: &KeyEvent) -> bool {
    // On Unix terminals, Ctrl+/ sends ASCII 0x1F, which crossterm decodes as Ctrl+7
    // (while Kitty/modern protocols decode it as Ctrl+/ and some terminals send Ctrl+_).
    key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(
            key.code,
            KeyCode::Char('/') | KeyCode::Char('_') | KeyCode::Char('7')
        )
}

fn handle_key(app: &mut App, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.should_quit = true;
        return;
    }

    if let Some(modal) = app.modal.clone() {
        handle_modal_key(app, modal, key);
        return;
    }

    // Inline live search bar handling
    if app.search_focused {
        if is_ctrl_slash(&key) {
            app.search_query.clear();
            app.search_focused = false;
            app.clamp_cursors();
            app.set_toast("Search filter cleared", false);
            return;
        }
        match key.code {
            KeyCode::Enter | KeyCode::Esc => {
                app.search_focused = false;
            }
            KeyCode::Char('q') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.search_focused = false;
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.search_query.clear();
                app.clamp_cursors();
            }
            KeyCode::Backspace => {
                app.search_query.pop();
                app.clamp_cursors();
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.search_query.push(ch);
                app.clamp_cursors();
            }
            _ => {}
        }
        return;
    }

    if is_ctrl_slash(&key) {
        if !app.search_query.is_empty() {
            app.search_query.clear();
            app.clamp_cursors();
            app.set_toast("Search filter cleared", false);
        }
        return;
    }

    match key.code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Char('?') => app.modal = Some(Modal::Help),

        // Pane resizing (keyboard: < > / Ctrl+←→ for left/right, - + / Ctrl+↑↓ for right top/bottom, 0 reset)
        KeyCode::Char('<') => app.adjust_left_pct(-3),
        KeyCode::Char('>') => app.adjust_left_pct(3),
        KeyCode::Char('-') => app.adjust_right_top_pct(-5),
        KeyCode::Char('+') | KeyCode::Char('=') => app.adjust_right_top_pct(5),
        KeyCode::Char('0') => app.reset_layout(),
        KeyCode::Left if key.modifiers.contains(KeyModifiers::CONTROL) => app.adjust_left_pct(-3),
        KeyCode::Right if key.modifiers.contains(KeyModifiers::CONTROL) => app.adjust_left_pct(3),
        KeyCode::Up if key.modifiers.contains(KeyModifiers::CONTROL) => app.adjust_right_top_pct(-5),
        KeyCode::Down if key.modifiers.contains(KeyModifiers::CONTROL) => app.adjust_right_top_pct(5),

        // Pane switching: h/l for Left<->Right, Tab only for Right Top<->Bottom
        KeyCode::Left | KeyCode::Char('h') => app.focus_left(),
        KeyCode::Right | KeyCode::Char('l') => app.focus_right(),
        KeyCode::Tab | KeyCode::BackTab => app.toggle_right_pane(),

        // Cursor navigation (including Vim Ctrl+U / Ctrl+D half-page scroll)
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            let step = app.half_page_size();
            app.move_cursor(-step);
        }
        KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            let step = app.half_page_size();
            app.move_cursor(step);
        }
        KeyCode::Down | KeyCode::Char('j') => app.move_cursor(1),
        KeyCode::Up | KeyCode::Char('k') => app.move_cursor(-1),
        KeyCode::PageDown => {
            let step = app.half_page_size() * 2;
            app.move_cursor(step);
        }
        KeyCode::PageUp => {
            let step = app.half_page_size() * 2;
            app.move_cursor(-step);
        }
        KeyCode::Home | KeyCode::Char('g') => app.jump_top(),
        KeyCode::End | KeyCode::Char('G') => app.jump_bottom(),

        // Reply to selected decode (Enter = shift reply / force Tx DF to target; R = normal reply)
        KeyCode::Enter => app.reply_selected(true),
        KeyCode::Char('R') => app.reply_selected(false),

        // Halt TX
        KeyCode::Char(' ') | KeyCode::Esc => {
            app.send(ClientCommand::HaltTx { auto_only: false });
            app.set_toast("Halt TX", false);
        }

        // Toggle Enable TX
        KeyCode::Char('e') => {
            let next = !app.status.tx_enabled;
            app.send(ClientCommand::EnableTx { enabled: next });
            app.set_toast(if next { "Enable TX: ON" } else { "Enable TX: OFF" }, false);
        }

        // Call CQ
        KeyCode::Char('c') => {
            app.send(ClientCommand::CallCq {
                enable_tx: true,
                text: None,
            });
            app.set_toast("Calling CQ (Tx6)", false);
        }

        // Toggle Even/Odd
        KeyCode::Char('t') => {
            let next = !app.status.tx_even;
            app.send(ClientCommand::SetTxEven { even: next });
            app.set_toast(if next { "TX Slot: EVEN" } else { "TX Slot: ODD" }, false);
        }

        // Toggle Hold Tx Freq
        KeyCode::Char('f') => {
            let next = !app.status.hold_tx_freq;
            app.send(ClientCommand::SetHoldTx { hold: next });
            app.set_toast(
                if next {
                    "Hold TX Freq: ON"
                } else {
                    "Hold TX Freq: OFF"
                },
                false,
            );
        }

        // Auto-clear TX DF & manual nudge
        KeyCode::Char('a') => app.auto_clear_tx_df(),
        KeyCode::Char('[') => app.nudge_tx_df(-50),
        KeyCode::Char(']') => app.nudge_tx_df(50),
        KeyCode::Char('{') => app.nudge_tx_df(-10),
        KeyCode::Char('}') => app.nudge_tx_df(10),

        // Tx1..Tx6 select (number keys = next, shifted symbols = now)
        KeyCode::Char('1') => select_tx(app, 1, false),
        KeyCode::Char('2') => select_tx(app, 2, false),
        KeyCode::Char('3') => select_tx(app, 3, false),
        KeyCode::Char('4') => select_tx(app, 4, false),
        KeyCode::Char('5') => select_tx(app, 5, false),
        KeyCode::Char('6') => select_tx(app, 6, false),
        KeyCode::Char('!') => select_tx(app, 1, true),
        KeyCode::Char('@') => select_tx(app, 2, true),
        KeyCode::Char('#') => select_tx(app, 3, true),
        KeyCode::Char('$') => select_tx(app, 4, true),
        KeyCode::Char('%') => select_tx(app, 5, true),
        KeyCode::Char('^') => select_tx(app, 6, true),

        // Edit Tx5 / Tx6
        KeyCode::Char('E') => app.open_edit_tx(5),
        KeyCode::Char('C') => app.open_edit_tx(6),

        // Band picker & manual frequency
        KeyCode::Char('b') => app.open_band_picker(),

        // Add extra ADIF log dynamically & View/Edit all logs
        KeyCode::Char('A') => {
            app.modal = Some(Modal::AddAdif {
                input: TextInput::new(""),
            });
        }
        KeyCode::Char('v') | KeyCode::Char('o') => {
            app.open_logbook_viewer();
        }

        // Log QSO, Tune
        KeyCode::Char('L') | KeyCode::Char('w') => {
            if app.status.dx_call.is_empty() && !app.status.log_prompt_open {
                app.set_toast("No active DX call to log", true);
            } else {
                let pwr = if !app.last_tx_power.is_empty() {
                    app.last_tx_power.clone()
                } else {
                    app.status.tx_power.clone()
                };
                let mut grid = app.status.dx_grid.clone();
                if grid.trim().is_empty() {
                    if let Some(found) = app.lookup_session_grid(&app.status.dx_call) {
                        grid = found.clone();
                        app.set_toast(format!("Auto-filled Grid {found} from Band Activity"), false);
                    }
                }
                app.modal = Some(Modal::LogPrompt(LogForm::from_prompt(
                    crate::protocol::LogPromptPayload {
                        call: app.status.dx_call.clone(),
                        grid,
                        mode: app.status.mode.clone(),
                        freq: app.status.dial_freq + app.status.tx_df as u64,
                        rpt_sent: app.status.report.clone(),
                        rpt_rcvd: String::new(),
                        tx_power: pwr,
                    },
                )));
            }
        }
        KeyCode::Char('u') => {
            let next = !app.status.tuning;
            app.send(ClientCommand::Tune { enabled: next });
            app.set_toast(if next { "Tune: ON" } else { "Tune: OFF" }, false);
        }

        // Per-pane clear (x) vs Clear all (X)
        KeyCode::Char('x') => app.clear_active_pane(),
        KeyCode::Char('X') => app.clear_all_panes(),

        // Filters
        KeyCode::Char('Q') => {
            app.cq_only = !app.cq_only;
            app.clamp_cursors();
            app.set_toast(
                if app.cq_only {
                    "Filter: CQ Only"
                } else {
                    "Filter: All Decodes"
                },
                false,
            );
        }
        KeyCode::Char('B') => {
            app.hide_b4 = !app.hide_b4;
            app.clamp_cursors();
            app.set_toast(
                if app.hide_b4 {
                    "Filter: Hide B4 on band+mode"
                } else {
                    "Filter: Show B4"
                },
                false,
            );
        }
        KeyCode::Char('/') => {
            app.search_focused = true;
        }
        _ => {}
    }
}

fn select_tx(app: &mut App, slot: u8, now: bool) {
    app.send(ClientCommand::SelectTx { slot, now });
    app.set_toast(
        format!("Selected Tx{slot}{}", if now { " (NOW)" } else { "" }),
        false,
    );
}

fn handle_text_input_key(input: &mut TextInput, key: &KeyEvent, uppercase: bool) -> bool {
    match key.code {
        KeyCode::Left if key.modifiers.contains(KeyModifiers::CONTROL) => {
            input.move_word_left();
            true
        }
        KeyCode::Right if key.modifiers.contains(KeyModifiers::CONTROL) => {
            input.move_word_right();
            true
        }
        KeyCode::Char('b') if key.modifiers.contains(KeyModifiers::ALT) => {
            input.move_word_left();
            true
        }
        KeyCode::Char('f') if key.modifiers.contains(KeyModifiers::ALT) => {
            input.move_word_right();
            true
        }
        KeyCode::Left => {
            input.move_left();
            true
        }
        KeyCode::Right => {
            input.move_right();
            true
        }
        KeyCode::Home => {
            input.move_home();
            true
        }
        KeyCode::End => {
            input.move_end();
            true
        }
        KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            input.move_home();
            true
        }
        KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            input.move_end();
            true
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            input.clear();
            true
        }
        KeyCode::Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            input.delete_word();
            true
        }
        KeyCode::Backspace => {
            input.backspace();
            true
        }
        KeyCode::Delete => {
            input.delete();
            true
        }
        KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            input.insert(if uppercase {
                ch.to_ascii_uppercase()
            } else {
                ch
            });
            true
        }
        _ => false,
    }
}

fn handle_modal_key(app: &mut App, modal: Modal, key: KeyEvent) {
    match modal {
        Modal::BandPicker {
            mut selected,
            mut freq_input,
        } => match key.code {
            KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => app.modal = None,
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                freq_input.clear();
                app.modal = Some(Modal::BandPicker {
                    selected,
                    freq_input,
                });
            }
            KeyCode::Down | KeyCode::Char('j') if freq_input.is_empty() => {
                if !app.bands.is_empty() {
                    selected = (selected + 1).min(app.bands.len() - 1);
                    app.modal = Some(Modal::BandPicker {
                        selected,
                        freq_input,
                    });
                }
            }
            KeyCode::Up | KeyCode::Char('k') if freq_input.is_empty() => {
                selected = selected.saturating_sub(1);
                app.modal = Some(Modal::BandPicker {
                    selected,
                    freq_input,
                });
            }
            KeyCode::Down => {
                freq_input.clear();
                if !app.bands.is_empty() {
                    selected = (selected + 1).min(app.bands.len() - 1);
                }
                app.modal = Some(Modal::BandPicker {
                    selected,
                    freq_input,
                });
            }
            KeyCode::Up => {
                freq_input.clear();
                selected = selected.saturating_sub(1);
                app.modal = Some(Modal::BandPicker {
                    selected,
                    freq_input,
                });
            }
            KeyCode::Backspace => {
                freq_input.pop();
                app.modal = Some(Modal::BandPicker {
                    selected,
                    freq_input,
                });
            }
            KeyCode::Char(ch)
                if ch.is_ascii_digit()
                    || matches!(ch, '.' | 'm' | 'M' | 'k' | 'K' | 'h' | 'H' | 'z' | 'Z') =>
            {
                if ch == 'k' && freq_input.is_empty() {
                    selected = selected.saturating_sub(1);
                } else {
                    freq_input.push(ch);
                }
                app.modal = Some(Modal::BandPicker {
                    selected,
                    freq_input,
                });
            }
            KeyCode::Enter => {
                if !freq_input.trim().is_empty() {
                    if app.submit_manual_freq(&freq_input) {
                        app.modal = None;
                    } else {
                        app.modal = Some(Modal::BandPicker {
                            selected,
                            freq_input,
                        });
                    }
                } else {
                    if let Some(band) = app.bands.get(selected).cloned() {
                        app.send(ClientCommand::SetBand { index: band.index });
                        app.set_toast(format!("Switching band -> {}", band.label), false);
                    }
                    app.modal = None;
                }
            }
            _ => {}
        },
        Modal::LogPrompt(mut form) => match key.code {
            KeyCode::Tab | KeyCode::Down => {
                form.field = (form.field + 1) % 6;
                app.modal = Some(Modal::LogPrompt(form));
            }
            KeyCode::BackTab | KeyCode::Up => {
                form.field = (form.field + 5) % 6;
                app.modal = Some(Modal::LogPrompt(form));
            }
            KeyCode::Char('q') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.send(ClientCommand::LogQso {
                    action: "reject".to_string(),
                    call: None,
                    grid: None,
                    rpt_sent: None,
                    rpt_rcvd: None,
                    tx_power: None,
                    comments: None,
                });
                app.modal = None;
            }
            KeyCode::Esc => {
                app.send(ClientCommand::LogQso {
                    action: "reject".to_string(),
                    call: None,
                    grid: None,
                    rpt_sent: None,
                    rpt_rcvd: None,
                    tx_power: None,
                    comments: None,
                });
                app.modal = None;
            }
            KeyCode::Enter => {
                let call = form.call.text.trim().to_ascii_uppercase();
                let grid = form.grid.text.trim().to_ascii_uppercase();
                let sent = form.rpt_sent.text.trim().to_string();
                let rcvd = form.rpt_rcvd.text.trim().to_string();
                let pwr = form.tx_power.text.trim().to_string();
                let comments = form.comments.text.trim().to_string();
                app.last_tx_power = pwr.clone();
                app.send(ClientCommand::LogQso {
                    action: "accept".to_string(),
                    call: Some(call.clone()),
                    grid: Some(grid),
                    rpt_sent: Some(sent),
                    rpt_rcvd: Some(rcvd),
                    tx_power: Some(pwr),
                    comments: Some(comments),
                });
                app.set_toast(format!("Logging QSO with {call}..."), false);
                app.modal = None;
            }
            _ => {
                let upper = form.field == 0 || form.field == 1;
                handle_text_input_key(form.active_field_mut(), &key, upper);
                app.modal = Some(Modal::LogPrompt(form));
            }
        },
        Modal::Logbook(mut state) => {
            // Sub-mode 1: editing a selected ADIF record
            if let Some(mut form) = state.editing.take() {
                match key.code {
                    KeyCode::Tab | KeyCode::Down => {
                        form.field = (form.field + 1) % 11;
                        state.editing = Some(form);
                        app.modal = Some(Modal::Logbook(state));
                    }
                    KeyCode::BackTab | KeyCode::Up => {
                        form.field = (form.field + 10) % 11;
                        state.editing = Some(form);
                        app.modal = Some(Modal::Logbook(state));
                    }
                    KeyCode::Char('q') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        app.modal = Some(Modal::Logbook(state));
                    }
                    KeyCode::Esc => {
                        app.modal = Some(Modal::Logbook(state));
                    }
                    KeyCode::Enter => {
                        let call = form.call.text.trim().to_ascii_uppercase();
                        let grid = form.grid.text.trim().to_ascii_uppercase();
                        let band = form.band.text.trim().to_ascii_lowercase();
                        let mode = form.mode.text.trim().to_ascii_uppercase();
                        let freq = form.freq.text.trim().to_string();
                        let sent = form.rst_sent.text.trim().to_string();
                        let rcvd = form.rst_rcvd.text.trim().to_string();
                        let pwr = form.tx_pwr.text.trim().to_string();
                        let date = form.date.text.trim().to_string();
                        let time = form.time.text.trim().to_string();
                        let comment = form.comment.text.trim().to_string();

                        let save_res = if let Some(doc) = state.docs.get_mut(form.doc_idx) {
                            if let Some(rec) = doc.records.get_mut(form.rec_idx) {
                                rec.set("call", &call);
                                rec.set("gridsquare", &grid);
                                rec.set("band", &band);
                                rec.set("mode", &mode);
                                rec.set("freq", &freq);
                                rec.set("rst_sent", &sent);
                                rec.set("rst_rcvd", &rcvd);
                                rec.set("tx_pwr", &pwr);
                                rec.set("qso_date", &date);
                                rec.set("time_on", &time);
                                rec.set("comment", &comment);
                                doc.save_atomic()
                            } else {
                                Err("Record index out of range".to_string())
                            }
                        } else {
                            Err("Document index out of range".to_string())
                        };

                        match save_res {
                            Ok(()) => {
                                state.rebuild_entries();
                                app.reload_logbook_from_disk();
                                app.set_toast(
                                    format!("Saved {call} to {}", form.file_name),
                                    false,
                                );
                            }
                            Err(e) => {
                                app.set_toast(e, true);
                                state.editing = Some(form);
                            }
                        }
                        app.modal = Some(Modal::Logbook(state));
                    }
                    _ => {
                        let upper = matches!(form.field, 0 | 1 | 3);
                        handle_text_input_key(form.active_field_mut(), &key, upper);
                        state.editing = Some(form);
                        app.modal = Some(Modal::Logbook(state));
                    }
                }
                return;
            }

            // Sub-mode 2: delete confirmation
            if state.confirm_delete {
                state.confirm_delete = false;
                if matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                    if let Some(entry) = state.selected_entry().cloned() {
                        let res = if let Some(doc) = state.docs.get_mut(entry.doc_idx) {
                            if entry.rec_idx < doc.records.len() {
                                doc.records.remove(entry.rec_idx);
                                doc.save_atomic()
                            } else {
                                Err("Record index out of range".to_string())
                            }
                        } else {
                            Err("Document index out of range".to_string())
                        };
                        match res {
                            Ok(()) => {
                                state.rebuild_entries();
                                app.reload_logbook_from_disk();
                                app.set_toast(
                                    format!("Deleted {} from {}", entry.call, entry.file_name),
                                    false,
                                );
                            }
                            Err(e) => app.set_toast(e, true),
                        }
                    }
                }
                app.modal = Some(Modal::Logbook(state));
                return;
            }

            // Sub-mode 3: inline search inside Logbook Viewer
            if state.search_focused {
                if is_ctrl_slash(&key) {
                    state.search.clear();
                    state.search_focused = false;
                    state.clamp_selection();
                    app.modal = Some(Modal::Logbook(state));
                    return;
                }
                match key.code {
                    KeyCode::Enter | KeyCode::Esc => state.search_focused = false,
                    KeyCode::Char('q') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        state.search_focused = false;
                    }
                    KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        state.search.clear();
                        state.clamp_selection();
                    }
                    KeyCode::Backspace => {
                        state.search.pop();
                        state.clamp_selection();
                    }
                    KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        state.search.push(ch);
                        state.clamp_selection();
                    }
                    _ => {}
                }
                app.modal = Some(Modal::Logbook(state));
                return;
            }

            if is_ctrl_slash(&key) {
                state.search.clear();
                state.clamp_selection();
                app.modal = Some(Modal::Logbook(state));
                return;
            }

            let len = state.filtered_indices().len();
            match key.code {
                KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => {
                    app.modal = None;
                }
                KeyCode::Char('/') => {
                    state.search_focused = true;
                    app.modal = Some(Modal::Logbook(state));
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    state.selected = state.selected.saturating_sub(10);
                    app.modal = Some(Modal::Logbook(state));
                }
                KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if len > 0 {
                        state.selected = (state.selected + 10).min(len - 1);
                    }
                    app.modal = Some(Modal::Logbook(state));
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if len > 0 {
                        state.selected = (state.selected + 1).min(len - 1);
                    }
                    app.modal = Some(Modal::Logbook(state));
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    state.selected = state.selected.saturating_sub(1);
                    app.modal = Some(Modal::Logbook(state));
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    state.selected = 0;
                    app.modal = Some(Modal::Logbook(state));
                }
                KeyCode::End | KeyCode::Char('G') => {
                    state.selected = len.saturating_sub(1);
                    app.modal = Some(Modal::Logbook(state));
                }
                KeyCode::Enter | KeyCode::Char('e') => {
                    if let Some(entry) = state.selected_entry() {
                        state.editing = Some(EditRecordForm::from_entry(entry));
                    }
                    app.modal = Some(Modal::Logbook(state));
                }
                KeyCode::Char('d') => {
                    if state.selected_entry().is_some() {
                        state.confirm_delete = true;
                    }
                    app.modal = Some(Modal::Logbook(state));
                }
                _ => {
                    app.modal = Some(Modal::Logbook(state));
                }
            }
        }
        Modal::EditTx { slot, mut input } => match key.code {
            KeyCode::Char('q') if key.modifiers.contains(KeyModifiers::CONTROL) => app.modal = None,
            KeyCode::Esc => app.modal = None,
            KeyCode::Enter => {
                app.send(ClientCommand::SetTxText {
                    slot,
                    text: input.text.clone(),
                });
                app.set_toast(format!("Updated Tx{slot}: {}", input.text), false);
                app.modal = None;
            }
            _ => {
                handle_text_input_key(&mut input, &key, true);
                app.modal = Some(Modal::EditTx { slot, input });
            }
        },
        Modal::AddAdif { mut input } => match key.code {
            KeyCode::Char('q') if key.modifiers.contains(KeyModifiers::CONTROL) => app.modal = None,
            KeyCode::Esc => app.modal = None,
            KeyCode::Enter => {
                app.add_extra_adif(&input.text);
                app.modal = None;
            }
            _ => {
                handle_text_input_key(&mut input, &key, false);
                app.modal = Some(Modal::AddAdif { input });
            }
        },
        Modal::Help => match key.code {
            KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Char('?') | KeyCode::Enter | KeyCode::Esc => {
                app.modal = None;
            }
            _ => {}
        },
    }
}
