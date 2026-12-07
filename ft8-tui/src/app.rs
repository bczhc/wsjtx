use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{Timelike, Utc};
use ratatui::layout::Rect;
use tokio::sync::mpsc;

use crate::adif_store::AdifDocument;
use crate::client::ClientEvent;
use crate::logbook::{
    distance_km_and_azimuth, extract_calling, extract_grid, extract_tx_call, grid_to_latlon,
    is_cq_message, mentions_call, normalize_call, parse_frequency_input, Logbook,
};
use crate::protocol::{
    BandInfo, ClientCommand, DecodePayload, LogPromptPayload, ServerEvent, StatusPayload, TxPayload,
};

const MAX_BAND_ACTIVITY: usize = 2000;
const MAX_MY_ACTIVITY: usize = 1000;
const MAX_NEW_CQ: usize = 300;
const NEW_CQ_EXPIRE_SECS: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    BandActivity,
    NewCq,
    MyActivity,
}

#[derive(Debug, Clone)]
pub enum ActivityKind {
    Decode {
        snr: i32,
        dt: f64,
        raw: String,
        low_confidence: bool,
    },
    Tx,
}

#[derive(Debug, Clone)]
pub struct ActivityItem {
    pub time: String,
    pub df: u32,
    #[allow(dead_code)]
    pub mode: String,
    pub message: String,
    pub kind: ActivityKind,
    pub tx_call: Option<String>,
    pub calling: String,
    pub grid: Option<String>,
    pub country: Option<String>,
    pub dist_km: Option<u32>,
    pub azimuth: Option<u16>,
    pub is_cq: bool,
    pub is_for_me: bool,
    pub is_dx: bool,
    /// Worked on current band with current mode (e.g. 20m FT8)
    pub b4_band_mode: bool,
    /// Worked on any band/mode
    pub b4_any: bool,
    /// Grid not yet worked on current band+mode
    pub is_new_grid: bool,
    /// DXCC not yet worked on current band+mode
    pub is_new_dxcc: bool,
    pub arrived_at: Instant,
}

impl ActivityItem {
    pub fn raw_for_reply(&self) -> Option<&str> {
        match &self.kind {
            ActivityKind::Decode { raw, .. } => Some(raw.as_str()),
            ActivityKind::Tx => None,
        }
    }

    pub fn is_tx(&self) -> bool {
        matches!(self.kind, ActivityKind::Tx)
    }

    pub fn snr(&self) -> i32 {
        match self.kind {
            ActivityKind::Decode { snr, .. } => snr,
            ActivityKind::Tx => -99,
        }
    }

    pub fn age_secs(&self) -> u64 {
        self.arrived_at.elapsed().as_secs()
    }
}

#[derive(Debug, Clone, Default)]
pub struct TextInput {
    pub text: String,
    /// Character index (0..=chars().count())
    pub cursor: usize,
}

impl TextInput {
    pub fn new(s: impl Into<String>) -> Self {
        let text = s.into();
        let cursor = text.chars().count();
        Self { text, cursor }
    }

    fn byte_index(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len())
    }

    pub fn len_chars(&self) -> usize {
        self.text.chars().count()
    }

    pub fn insert(&mut self, ch: char) {
        let idx = self.byte_index(self.cursor);
        self.text.insert(idx, ch);
        self.cursor += 1;
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let prev = self.cursor - 1;
        let start = self.byte_index(prev);
        let end = self.byte_index(self.cursor);
        self.text.replace_range(start..end, "");
        self.cursor = prev;
    }

    pub fn delete(&mut self) {
        let len = self.len_chars();
        if self.cursor >= len {
            return;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(self.cursor + 1);
        self.text.replace_range(start..end, "");
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        let len = self.len_chars();
        if self.cursor < len {
            self.cursor += 1;
        }
    }

    pub fn move_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor = self.len_chars();
    }

    pub fn move_word_left(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let mut p = self.cursor.min(chars.len());
        while p > 0 && chars[p - 1].is_whitespace() {
            p -= 1;
        }
        while p > 0 && !chars[p - 1].is_whitespace() {
            p -= 1;
        }
        self.cursor = p;
    }

    pub fn move_word_right(&mut self) {
        let chars: Vec<char> = self.text.chars().collect();
        let len = chars.len();
        let mut p = self.cursor.min(len);
        while p < len && !chars[p].is_whitespace() {
            p += 1;
        }
        while p < len && chars[p].is_whitespace() {
            p += 1;
        }
        self.cursor = p;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    pub fn delete_word(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let mut p = self.cursor;
        while p > 0 && chars[p - 1].is_whitespace() {
            p -= 1;
        }
        while p > 0 && !chars[p - 1].is_whitespace() {
            p -= 1;
        }
        let start = self.byte_index(p);
        let end = self.byte_index(self.cursor);
        self.text.replace_range(start..end, "");
        self.cursor = p;
    }

    pub fn split_at_cursor(&self) -> (String, String, String) {
        let chars: Vec<char> = self.text.chars().collect();
        let pos = self.cursor.min(chars.len());
        let before: String = chars[..pos].iter().collect();
        let cur = if pos < chars.len() {
            chars[pos].to_string()
        } else {
            " ".to_string()
        };
        let after: String = if pos < chars.len() {
            chars[pos + 1..].iter().collect()
        } else {
            String::new()
        };
        (before, cur, after)
    }
}

#[derive(Debug, Clone)]
pub struct LogForm {
    pub call: TextInput,
    pub grid: TextInput,
    pub mode: String,
    pub freq: u64,
    pub rpt_sent: TextInput,
    pub rpt_rcvd: TextInput,
    pub tx_power: TextInput,
    pub comments: TextInput,
    /// 0=Call, 1=Grid, 2=Sent, 3=Rcvd, 4=Pwr, 5=Comments
    pub field: usize,
}

impl LogForm {
    pub fn from_prompt(p: LogPromptPayload) -> Self {
        Self {
            call: TextInput::new(p.call),
            grid: TextInput::new(p.grid),
            mode: p.mode,
            freq: p.freq,
            rpt_sent: TextInput::new(p.rpt_sent),
            rpt_rcvd: TextInput::new(p.rpt_rcvd),
            tx_power: TextInput::new(p.tx_power),
            comments: TextInput::new(""),
            field: 1,
        }
    }

    pub fn active_field_mut(&mut self) -> &mut TextInput {
        match self.field {
            0 => &mut self.call,
            1 => &mut self.grid,
            2 => &mut self.rpt_sent,
            3 => &mut self.rpt_rcvd,
            4 => &mut self.tx_power,
            _ => &mut self.comments,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragTarget {
    VerticalSplit,
    HorizontalSplit,
}

#[derive(Debug, Clone)]
pub struct LogEntryItem {
    pub doc_idx: usize,
    pub rec_idx: usize,
    pub file_name: String,
    pub date: String,
    pub time: String,
    pub call: String,
    pub grid: String,
    pub band: String,
    pub mode: String,
    pub freq: String,
    pub rst_sent: String,
    pub rst_rcvd: String,
    pub tx_pwr: String,
    pub comment: String,
}

#[derive(Debug, Clone)]
pub struct EditRecordForm {
    pub doc_idx: usize,
    pub rec_idx: usize,
    pub file_name: String,
    pub call: TextInput,
    pub grid: TextInput,
    pub band: TextInput,
    pub mode: TextInput,
    pub freq: TextInput,
    pub rst_sent: TextInput,
    pub rst_rcvd: TextInput,
    pub tx_pwr: TextInput,
    pub date: TextInput,
    pub time: TextInput,
    pub comment: TextInput,
    /// 0=Call, 1=Grid, 2=Band, 3=Mode, 4=Freq, 5=Sent, 6=Rcvd, 7=Pwr, 8=Date, 9=Time, 10=Comment
    pub field: usize,
}

impl EditRecordForm {
    pub fn from_entry(e: &LogEntryItem) -> Self {
        Self {
            doc_idx: e.doc_idx,
            rec_idx: e.rec_idx,
            file_name: e.file_name.clone(),
            call: TextInput::new(e.call.clone()),
            grid: TextInput::new(e.grid.clone()),
            band: TextInput::new(e.band.clone()),
            mode: TextInput::new(e.mode.clone()),
            freq: TextInput::new(e.freq.clone()),
            rst_sent: TextInput::new(e.rst_sent.clone()),
            rst_rcvd: TextInput::new(e.rst_rcvd.clone()),
            tx_pwr: TextInput::new(e.tx_pwr.clone()),
            date: TextInput::new(e.date.clone()),
            time: TextInput::new(e.time.clone()),
            comment: TextInput::new(e.comment.clone()),
            field: 1,
        }
    }

    pub fn active_field_mut(&mut self) -> &mut TextInput {
        match self.field {
            0 => &mut self.call,
            1 => &mut self.grid,
            2 => &mut self.band,
            3 => &mut self.mode,
            4 => &mut self.freq,
            5 => &mut self.rst_sent,
            6 => &mut self.rst_rcvd,
            7 => &mut self.tx_pwr,
            8 => &mut self.date,
            9 => &mut self.time,
            _ => &mut self.comment,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogbookViewState {
    pub docs: Vec<AdifDocument>,
    pub entries: Vec<LogEntryItem>,
    pub selected: usize,
    pub scroll_offset: usize,
    pub search: String,
    pub search_focused: bool,
    pub editing: Option<EditRecordForm>,
    pub confirm_delete: bool,
}

impl LogbookViewState {
    pub fn rebuild_entries(&mut self) {
        self.entries.clear();
        for (doc_idx, doc) in self.docs.iter().enumerate() {
            let file_name = doc
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("log.adi")
                .to_string();
            for (rec_idx, rec) in doc.records.iter().enumerate() {
                self.entries.push(LogEntryItem {
                    doc_idx,
                    rec_idx,
                    file_name: file_name.clone(),
                    date: rec.date().to_string(),
                    time: rec.time().to_string(),
                    call: rec.call().to_string(),
                    grid: rec.grid().to_string(),
                    band: rec.band().to_string(),
                    mode: rec.mode().to_string(),
                    freq: rec.freq().to_string(),
                    rst_sent: rec.rst_sent().to_string(),
                    rst_rcvd: rec.rst_rcvd().to_string(),
                    tx_pwr: rec.tx_pwr().to_string(),
                    comment: rec.comment().to_string(),
                });
            }
        }
        // Sort newest first by (date, time) descending, then doc/rec order descending
        self.entries.sort_by(|a, b| {
            b.date
                .cmp(&a.date)
                .then_with(|| b.time.cmp(&a.time))
                .then_with(|| b.rec_idx.cmp(&a.rec_idx))
        });
        let len = self.filtered_indices().len();
        if len == 0 {
            self.selected = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }

    pub fn filtered_indices(&self) -> Vec<usize> {
        let q = self.search.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if q.is_empty() {
                    return true;
                }
                e.call.to_ascii_lowercase().contains(&q)
                    || e.grid.to_ascii_lowercase().contains(&q)
                    || e.band.to_ascii_lowercase().contains(&q)
                    || e.mode.to_ascii_lowercase().contains(&q)
                    || e.date.to_ascii_lowercase().contains(&q)
                    || e.comment.to_ascii_lowercase().contains(&q)
                    || e.file_name.to_ascii_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn clamp_selection(&mut self) {
        let len = self.filtered_indices().len();
        if len == 0 {
            self.selected = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }

    pub fn selected_entry(&self) -> Option<&LogEntryItem> {
        let indices = self.filtered_indices();
        let real = *indices.get(self.selected)?;
        self.entries.get(real)
    }
}

#[derive(Debug, Clone)]
pub enum Modal {
    BandPicker { selected: usize, freq_input: String },
    LogPrompt(LogForm),
    Logbook(LogbookViewState),
    EditTx { slot: u8, input: TextInput },
    AddAdif { input: TextInput },
    Help,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub is_error: bool,
    pub expires_at: Instant,
}

pub struct App {
    pub connected: bool,
    pub disconnect_reason: String,
    pub wsjtx_version: String,
    pub status: StatusPayload,
    pub bands: Vec<BandInfo>,
    pub logbook: Logbook,
    pub primary_log_loaded: bool,
    pub cty_loaded: bool,
    pub cli_log_path: Option<PathBuf>,
    pub cli_extra_logs: Vec<PathBuf>,
    pub cli_cty_path: Option<PathBuf>,
    pub cli_tx_serial: Option<String>,
    pub cli_tx_serial_baud: u32,

    pub band_activity: Vec<ActivityItem>,
    pub new_cq: Vec<ActivityItem>,
    pub my_activity: Vec<ActivityItem>,
    /// Live session cache of callsign -> latest observed grid (survives clearing panes)
    pub session_grids: HashMap<String, String>,

    pub active_pane: Pane,
    pub last_right_pane: Pane,
    pub band_cursor: usize,
    pub band_follow: bool,
    pub band_scroll_offset: usize,

    pub cq_cursor: usize,
    /// For New CQ (sorted by Age ascending, 0s at top), follow means stick to row 0 (top)
    pub cq_follow: bool,
    pub cq_scroll_offset: usize,

    pub my_cursor: usize,
    pub my_follow: bool,
    pub my_scroll_offset: usize,

    pub cq_only: bool,
    pub hide_b4: bool,
    pub search_query: String,
    pub search_focused: bool,
    pub last_tx_power: String,

    pub modal: Option<Modal>,
    pub toast: Option<Toast>,
    pub should_quit: bool,

    // Pane split proportions (resizable via keyboard or mouse drag)
    pub left_pct: u16,
    pub right_top_pct: u16,
    pub panes_area: Rect,
    pub right_col_x: u16,
    pub right_split_y: u16,
    pub dragging: Option<DragTarget>,

    // Cached layout areas & visible row maps for accurate mouse hit-testing
    pub band_list_area: Rect,
    pub band_visible_rows: Vec<Option<usize>>,
    pub cq_list_area: Rect,
    pub my_list_area: Rect,
    pub last_click: Option<(Pane, usize, Instant)>,

    cmd_tx: mpsc::UnboundedSender<ClientCommand>,
}

impl App {
    pub fn new(
        cmd_tx: mpsc::UnboundedSender<ClientCommand>,
        cli_log_path: Option<PathBuf>,
        cli_extra_logs: Vec<PathBuf>,
        cli_cty_path: Option<PathBuf>,
        cli_tx_serial: Option<String>,
        cli_tx_serial_baud: u32,
    ) -> Self {
        let mut app = Self {
            connected: false,
            disconnect_reason: "Connecting to WSJT-X...".to_string(),
            wsjtx_version: String::new(),
            status: StatusPayload::default(),
            bands: Vec::new(),
            logbook: Logbook::default(),
            primary_log_loaded: false,
            cty_loaded: false,
            cli_log_path,
            cli_extra_logs,
            cli_cty_path,
            cli_tx_serial,
            cli_tx_serial_baud,
            band_activity: Vec::new(),
            new_cq: Vec::new(),
            my_activity: Vec::new(),
            session_grids: HashMap::new(),
            active_pane: Pane::BandActivity,
            last_right_pane: Pane::NewCq,
            band_cursor: 0,
            band_follow: true,
            band_scroll_offset: 0,
            cq_cursor: 0,
            cq_follow: true,
            cq_scroll_offset: 0,
            my_cursor: 0,
            my_follow: true,
            my_scroll_offset: 0,
            cq_only: false,
            hide_b4: false,
            search_query: String::new(),
            search_focused: false,
            last_tx_power: String::new(),
            modal: None,
            toast: None,
            should_quit: false,
            left_pct: 45,
            right_top_pct: 55,
            panes_area: Rect::default(),
            right_col_x: 0,
            right_split_y: 0,
            dragging: None,
            band_list_area: Rect::default(),
            band_visible_rows: Vec::new(),
            cq_list_area: Rect::default(),
            my_list_area: Rect::default(),
            last_click: None,
            cmd_tx,
        };
        app.try_load_logbook_and_cty(None, None);
        let extra = app.cli_extra_logs.clone();
        for p in extra {
            let _ = app.logbook.load_adif(&p);
        }
        app
    }

    pub fn effective_mode(&self) -> &str {
        if self.status.mode.is_empty() {
            "FT8"
        } else {
            &self.status.mode
        }
    }

    pub fn try_load_logbook_and_cty(&mut self, log_hint: Option<&str>, data_dir_hint: Option<&str>) {
        if !self.primary_log_loaded {
            let mut candidates = Vec::new();
            if let Some(ref p) = self.cli_log_path {
                candidates.push(p.clone());
            }
            if let Some(p) = log_hint.filter(|s| !s.is_empty()) {
                candidates.push(PathBuf::from(p));
            }
            if let Ok(home) = std::env::var("HOME") {
                candidates.push(PathBuf::from(home).join(".local/share/WSJT-X/wsjtx_log.adi"));
            }
            for path in candidates {
                if path.exists() && self.logbook.load_adif(&path).is_ok() {
                    self.primary_log_loaded = true;
                    break;
                }
            }
        }

        if !self.cty_loaded {
            let mut candidates = Vec::new();
            if let Some(ref p) = self.cli_cty_path {
                candidates.push(p.clone());
            }
            if let Some(dir) = data_dir_hint.filter(|s| !s.is_empty()) {
                candidates.push(Path::new(dir).join("cty.dat"));
            }
            if let Ok(home) = std::env::var("HOME") {
                candidates.push(PathBuf::from(home).join(".local/share/WSJT-X/cty.dat"));
            }
            candidates.push(PathBuf::from("/usr/local/share/wsjtx/cty.dat"));
            candidates.push(PathBuf::from("/usr/share/wsjtx/cty.dat"));
            candidates.push(PathBuf::from("cty.dat"));
            candidates.push(PathBuf::from("../cty.dat"));

            for path in candidates {
                if path.exists() && self.logbook.load_cty(&path) > 0 {
                    self.cty_loaded = true;
                    break;
                }
            }
        }
    }

    pub fn add_extra_adif(&mut self, raw_path: &str) {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return;
        }
        match self.logbook.load_adif(Path::new(trimmed)) {
            Ok(n) => {
                self.recompute_flags();
                self.rebuild_new_cq();
                self.set_toast(
                    format!(
                        "Loaded {n} QSOs from {trimmed} (total {} logs)",
                        self.logbook.loaded_adif_paths.len()
                    ),
                    false,
                );
            }
            Err(e) => self.set_toast(e, true),
        }
    }

    pub fn send(&self, cmd: ClientCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn set_toast(&mut self, text: impl Into<String>, is_error: bool) {
        self.toast = Some(Toast {
            text: text.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(4),
        });
    }

    pub fn tick(&mut self) {
        if let Some(ref t) = self.toast {
            if Instant::now() >= t.expires_at {
                self.toast = None;
            }
        }
        // Auto-expire stale New CQ entries (> 3 min) and keep sorted by Age ascending
        let before = self.new_cq.len();
        self.new_cq.retain(|it| it.age_secs() <= NEW_CQ_EXPIRE_SECS);
        if self.new_cq.len() != before {
            self.clamp_cursors();
        }
    }

    pub fn handle_client_event(&mut self, ev: ClientEvent) {
        match ev {
            ClientEvent::Connected => {
                self.connected = true;
                self.disconnect_reason.clear();
                self.set_toast("Connected to WSJT-X", false);
            }
            ClientEvent::Disconnected(reason) => {
                self.connected = false;
                self.disconnect_reason = reason;
            }
            ClientEvent::Server(sev) => self.handle_server_event(sev),
        }
    }

    fn handle_server_event(&mut self, sev: ServerEvent) {
        match sev {
            ServerEvent::Hello(h) => {
                self.wsjtx_version = h.version;
                self.bands = h.bands;
                self.band_activity.clear();
                self.new_cq.clear();
                self.my_activity.clear();
                self.band_cursor = 0;
                self.cq_cursor = 0;
                self.my_cursor = 0;
                self.band_follow = true;
                self.cq_follow = true;
                self.my_follow = true;
                self.try_load_logbook_and_cty(Some(&h.log_path), Some(&h.data_dir));
                if let Some(ref dev) = self.cli_tx_serial {
                    self.send(ClientCommand::SetTxSerial {
                        device: dev.clone(),
                        baud: self.cli_tx_serial_baud,
                    });
                }
            }
            ServerEvent::Status(st) => {
                let meta_changed = (st.band != self.status.band && !st.band.is_empty())
                    || (st.mode != self.status.mode && !st.mode.is_empty())
                    || (st.my_grid != self.status.my_grid && !st.my_grid.is_empty())
                    || (st.my_call != self.status.my_call && !st.my_call.is_empty());
                let log_closed = !st.log_prompt_open && self.status.log_prompt_open;
                if self.last_tx_power.is_empty() && !st.tx_power.is_empty() {
                    self.last_tx_power = st.tx_power.clone();
                }
                self.status = st;
                if meta_changed {
                    self.recompute_flags();
                    self.rebuild_new_cq();
                }
                if log_closed && matches!(self.modal, Some(Modal::LogPrompt(_))) {
                    self.modal = None;
                }
            }
            ServerEvent::Decode(d) => {
                self.push_decode(d);
            }
            ServerEvent::Tx(t) => {
                self.push_tx(t);
            }
            ServerEvent::LogPrompt(mut p) => {
                self.search_focused = false;
                if p.tx_power.is_empty() && !self.last_tx_power.is_empty() {
                    p.tx_power = self.last_tx_power.clone();
                }
                if p.grid.trim().is_empty() {
                    if let Some(found) = self.lookup_session_grid(&p.call) {
                        p.grid = found.clone();
                        self.set_toast(format!("Auto-filled Grid {found} from Band Activity"), false);
                    }
                }
                self.modal = Some(Modal::LogPrompt(LogForm::from_prompt(p)));
            }
            ServerEvent::QsoLogged(q) => {
                self.logbook
                    .record_live_qso(&q.call, &q.band, &q.mode, Some(&q.grid));
                self.recompute_flags();
                self.rebuild_new_cq();
                if matches!(self.modal, Some(Modal::LogPrompt(_))) {
                    self.modal = None;
                }
                self.set_toast(
                    format!(
                        "Logged {} ({} {}) {} / {}",
                        q.call, q.band, q.mode, q.rpt_sent, q.rpt_rcvd
                    ),
                    false,
                );
            }
            ServerEvent::Clear { window } => {
                if window == 0 || window == 2 {
                    self.band_activity.clear();
                    self.band_cursor = 0;
                    self.band_follow = true;
                }
                if window == 1 || window == 2 {
                    self.my_activity.clear();
                    self.my_cursor = 0;
                    self.my_follow = true;
                }
                if window == 2 {
                    self.new_cq.clear();
                    self.cq_cursor = 0;
                    self.cq_follow = true;
                }
            }
            ServerEvent::Ack { cmd, message } => {
                if !message.is_empty() {
                    self.set_toast(format!("{cmd}: {message}"), false);
                }
            }
            ServerEvent::Error { cmd, message } => {
                self.set_toast(format!("{cmd}: {message}"), true);
            }
        }
    }

    fn compute_dist_azim(&self, grid: Option<&str>, tx_call: Option<&str>) -> (Option<u32>, Option<u16>) {
        let Some((my_lat, my_lon)) = grid_to_latlon(&self.status.my_grid) else {
            return (None, None);
        };
        let target_coords = grid
            .and_then(grid_to_latlon)
            .or_else(|| tx_call.and_then(|c| self.logbook.lookup_entity(c)).map(|e| (e.lat, e.lon)));
        let Some((t_lat, t_lon)) = target_coords else {
            return (None, None);
        };
        let (d, a) = distance_km_and_azimuth(my_lat, my_lon, t_lat, t_lon);
        (Some(d), Some(a))
    }

    fn build_decode_item(&self, d: DecodePayload) -> ActivityItem {
        let tx_call = extract_tx_call(&d.message);
        let calling = extract_calling(&d.message);
        let grid = extract_grid(&d.message);
        let country = tx_call
            .as_deref()
            .and_then(|c| self.logbook.lookup_country(c))
            .map(|s| s.to_string());
        let (dist_km, azimuth) = self.compute_dist_azim(grid.as_deref(), tx_call.as_deref());

        let is_cq = is_cq_message(&d.message);
        let is_for_me = mentions_call(&d.message, &self.status.my_call);
        let is_dx = !self.status.dx_call.is_empty()
            && mentions_call(&d.message, &self.status.dx_call);
        let mode = self.effective_mode();
        let b4_band_mode = tx_call
            .as_deref()
            .map(|c| {
                self.logbook
                    .is_worked_on_band_mode(c, &self.status.band, mode)
            })
            .unwrap_or(false);
        let b4_any = tx_call
            .as_deref()
            .map(|c| self.logbook.is_worked_any(c))
            .unwrap_or(false);
        let is_new_grid = grid
            .as_deref()
            .map(|g| {
                !self
                    .logbook
                    .is_grid_worked_on_band_mode(g, &self.status.band, mode)
            })
            .unwrap_or(false);
        let is_new_dxcc = country
            .as_deref()
            .map(|c| {
                !self
                    .logbook
                    .is_dxcc_worked_on_band_mode(c, &self.status.band, mode)
            })
            .unwrap_or(false);

        let arrived_at = if d.is_new {
            Instant::now()
        } else {
            estimate_replay_instant(&d.time, self.status.tr_period.max(15))
        };

        ActivityItem {
            time: d.time,
            df: d.df,
            mode: d.mode,
            message: d.message,
            kind: ActivityKind::Decode {
                snr: d.snr,
                dt: d.dt,
                raw: d.raw,
                low_confidence: d.low_confidence,
            },
            tx_call,
            calling,
            grid,
            country,
            dist_km,
            azimuth,
            is_cq,
            is_for_me,
            is_dx,
            b4_band_mode,
            b4_any,
            is_new_grid,
            is_new_dxcc,
            arrived_at,
        }
    }

    fn is_relevant_to_me(&self, item: &ActivityItem) -> bool {
        if item.is_tx() || item.is_for_me || item.is_dx {
            return true;
        }
        if self.status.rx_df > 0 && item.df.abs_diff(self.status.rx_df) <= 12 {
            return true;
        }
        false
    }

    fn qualifies_for_new_cq(&self, item: &ActivityItem) -> bool {
        if !item.is_cq || item.b4_band_mode || item.age_secs() > NEW_CQ_EXPIRE_SECS {
            return false;
        }
        let Some(ref call) = item.tx_call else {
            return false;
        };
        let my = normalize_call(&self.status.my_call);
        if !my.is_empty() && *call == my {
            return false;
        }
        true
    }

    fn sort_new_cq(&mut self) {
        // Sort by Age ascending (smallest age = 0s at top!), then stronger SNR first
        self.new_cq.sort_by(|a, b| {
            a.age_secs()
                .cmp(&b.age_secs())
                .then_with(|| b.arrived_at.cmp(&a.arrived_at))
                .then_with(|| b.snr().cmp(&a.snr()))
                .then_with(|| a.tx_call.cmp(&b.tx_call))
        });
    }

    fn upsert_new_cq(&mut self, item: ActivityItem) {
        let Some(ref call) = item.tx_call else {
            return;
        };
        if let Some(pos) = self
            .new_cq
            .iter()
            .position(|existing| existing.tx_call.as_deref() == Some(call.as_str()))
        {
            // Keep the newer decode if replay came in out-of-order
            if item.arrived_at >= self.new_cq[pos].arrived_at {
                self.new_cq[pos] = item;
            }
        } else {
            self.new_cq.push(item);
        }
        self.sort_new_cq();
        if self.new_cq.len() > MAX_NEW_CQ {
            self.new_cq.truncate(MAX_NEW_CQ);
        }
        // Never stay paused on Call Roster: always snap to newest (0s) at top on arrival
        self.cq_cursor = 0;
        self.cq_follow = true;
    }

    pub fn rebuild_new_cq(&mut self) {
        self.new_cq.clear();
        let items: Vec<ActivityItem> = self
            .band_activity
            .iter()
            .filter(|it| self.qualifies_for_new_cq(it))
            .cloned()
            .collect();
        for it in items {
            self.upsert_new_cq(it);
        }
        self.clamp_cursors();
    }

    /// Look up the latest observed grid for `call` from live Band Activity / My Activity
    /// (preferring CQ messages first, then any decode from that callsign, then session cache).
    pub fn lookup_session_grid(&self, call: &str) -> Option<String> {
        let target = normalize_call(call);
        if target.is_empty() {
            return None;
        }
        // 1. Prefer newest CQ decode in Band Activity with a grid
        if let Some(g) = self
            .band_activity
            .iter()
            .rev()
            .find(|it| it.is_cq && it.tx_call.as_deref() == Some(target.as_str()) && it.grid.is_some())
            .and_then(|it| it.grid.clone())
        {
            return Some(g);
        }
        // 2. Any newest decode from this callsign in Band Activity or My Activity carrying a grid
        if let Some(g) = self
            .band_activity
            .iter()
            .rev()
            .chain(self.my_activity.iter().rev())
            .find(|it| it.tx_call.as_deref() == Some(target.as_str()) && it.grid.is_some())
            .and_then(|it| it.grid.clone())
        {
            return Some(g);
        }
        // 3. Fallback to session cache (even if user cleared Band Activity)
        self.session_grids.get(&target).cloned()
    }

    fn push_decode(&mut self, d: DecodePayload) {
        let item = self.build_decode_item(d);
        if let (Some(ref call), Some(ref g)) = (&item.tx_call, &item.grid) {
            self.session_grids.insert(call.clone(), g.clone());
        }
        let relevant = self.is_relevant_to_me(&item);
        let for_new_cq = self.qualifies_for_new_cq(&item);

        self.band_activity.push(item.clone());
        if self.band_activity.len() > MAX_BAND_ACTIVITY {
            self.band_activity.remove(0);
            if !self.band_follow && self.band_cursor > 0 {
                self.band_cursor -= 1;
            }
        }
        if self.band_follow {
            let len = self.filtered_band_indices().len();
            if len > 0 {
                self.band_cursor = len - 1;
            }
        }

        if for_new_cq {
            self.upsert_new_cq(item.clone());
        }

        if relevant {
            self.my_activity.push(item);
            if self.my_activity.len() > MAX_MY_ACTIVITY {
                self.my_activity.remove(0);
            }
            // Always auto-follow to newest line in My Activity on new arrival
            let len = self.filtered_my_indices().len();
            self.my_cursor = len.saturating_sub(1);
            self.my_follow = true;
        }
    }

    fn push_tx(&mut self, t: TxPayload) {
        let arrived_at = if t.is_new {
            Instant::now()
        } else {
            estimate_replay_instant(&t.time, self.status.tr_period.max(15))
        };
        let item = ActivityItem {
            time: t.time,
            df: t.df,
            mode: t.mode,
            message: t.message,
            kind: ActivityKind::Tx,
            tx_call: None,
            calling: String::new(),
            grid: None,
            country: None,
            dist_km: None,
            azimuth: None,
            is_cq: false,
            is_for_me: false,
            is_dx: false,
            b4_band_mode: false,
            b4_any: false,
            is_new_grid: false,
            is_new_dxcc: false,
            arrived_at,
        };
        self.my_activity.push(item);
        if self.my_activity.len() > MAX_MY_ACTIVITY {
            self.my_activity.remove(0);
        }
        // Always auto-follow to newest line in My Activity on new TX
        let len = self.filtered_my_indices().len();
        self.my_cursor = len.saturating_sub(1);
        self.my_follow = true;
    }

    fn recompute_flags(&mut self) {
        let mode = self.effective_mode().to_string();
        let band = self.status.band.clone();
        let my_call = self.status.my_call.clone();
        let my_coords = grid_to_latlon(&self.status.my_grid);

        for list in [&mut self.band_activity, &mut self.my_activity, &mut self.new_cq] {
            for item in list.iter_mut() {
                if let Some(ref call) = item.tx_call {
                    item.b4_band_mode = self.logbook.is_worked_on_band_mode(call, &band, &mode);
                    item.b4_any = self.logbook.is_worked_any(call);
                    if item.country.is_none() {
                        item.country = self.logbook.lookup_country(call).map(|s| s.to_string());
                    }
                }
                item.is_new_grid = item
                    .grid
                    .as_deref()
                    .map(|g| !self.logbook.is_grid_worked_on_band_mode(g, &band, &mode))
                    .unwrap_or(false);
                item.is_new_dxcc = item
                    .country
                    .as_deref()
                    .map(|c| !self.logbook.is_dxcc_worked_on_band_mode(c, &band, &mode))
                    .unwrap_or(false);
                item.is_for_me = mentions_call(&item.message, &my_call);

                if let Some((my_lat, my_lon)) = my_coords {
                    let target_coords = item.grid.as_deref().and_then(grid_to_latlon).or_else(|| {
                        item.tx_call
                            .as_deref()
                            .and_then(|c| self.logbook.lookup_entity(c))
                            .map(|e| (e.lat, e.lon))
                    });
                    if let Some((t_lat, t_lon)) = target_coords {
                        let (d, a) = distance_km_and_azimuth(my_lat, my_lon, t_lat, t_lon);
                        item.dist_km = Some(d);
                        item.azimuth = Some(a);
                    }
                }
            }
        }
    }

    fn matches_search(item: &ActivityItem, q: &str) -> bool {
        if q.is_empty() {
            return true;
        }
        if item.message.to_ascii_lowercase().contains(q) {
            return true;
        }
        if item
            .tx_call
            .as_deref()
            .map(|c| c.to_ascii_lowercase().contains(q))
            .unwrap_or(false)
        {
            return true;
        }
        if item
            .grid
            .as_deref()
            .map(|g| g.to_ascii_lowercase().contains(q))
            .unwrap_or(false)
        {
            return true;
        }
        if item
            .country
            .as_deref()
            .map(|c| c.to_ascii_lowercase().contains(q))
            .unwrap_or(false)
        {
            return true;
        }
        false
    }

    pub fn filtered_band_indices(&self) -> Vec<usize> {
        let q = self.search_query.trim().to_ascii_lowercase();
        self.band_activity
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                if self.cq_only && !item.is_cq && !item.is_for_me {
                    return false;
                }
                if self.hide_b4 && item.b4_band_mode && !item.is_for_me {
                    return false;
                }
                Self::matches_search(item, &q)
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn filtered_new_cq_indices(&self) -> Vec<usize> {
        let q = self.search_query.trim().to_ascii_lowercase();
        self.new_cq
            .iter()
            .enumerate()
            .filter(|(_, item)| Self::matches_search(item, &q))
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn filtered_my_indices(&self) -> Vec<usize> {
        let q = self.search_query.trim().to_ascii_lowercase();
        self.my_activity
            .iter()
            .enumerate()
            .filter(|(_, item)| Self::matches_search(item, &q))
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn clamp_cursors(&mut self) {
        let blen = self.filtered_band_indices().len();
        if blen == 0 {
            self.band_cursor = 0;
        } else if self.band_follow || self.band_cursor >= blen {
            self.band_cursor = blen - 1;
        }

        let clen = self.filtered_new_cq_indices().len();
        if clen == 0 {
            self.cq_cursor = 0;
        } else if self.cq_follow {
            self.cq_cursor = 0;
        } else if self.cq_cursor >= clen {
            self.cq_cursor = clen - 1;
        }

        let mlen = self.filtered_my_indices().len();
        if mlen == 0 {
            self.my_cursor = 0;
        } else if self.my_follow || self.my_cursor >= mlen {
            self.my_cursor = mlen - 1;
        }
    }

    pub fn focus_left(&mut self) {
        self.active_pane = Pane::BandActivity;
    }

    pub fn focus_right(&mut self) {
        self.active_pane = self.last_right_pane;
    }

    pub fn toggle_right_pane(&mut self) {
        let next = match self.active_pane {
            Pane::NewCq => Pane::MyActivity,
            Pane::MyActivity => Pane::NewCq,
            Pane::BandActivity => self.last_right_pane,
        };
        self.active_pane = next;
        self.last_right_pane = next;
    }

    pub fn half_page_size(&self) -> isize {
        let h = match self.active_pane {
            Pane::BandActivity => self.band_list_area.height,
            Pane::NewCq => self.cq_list_area.height,
            Pane::MyActivity => self.my_list_area.height,
        };
        (h / 2).max(1) as isize
    }

    pub fn move_cursor(&mut self, delta: isize) {
        match self.active_pane {
            Pane::BandActivity => {
                let len = self.filtered_band_indices().len();
                if len == 0 {
                    return;
                }
                let next = (self.band_cursor as isize + delta).clamp(0, (len - 1) as isize) as usize;
                self.band_cursor = next;
                self.band_follow = next == len - 1;
            }
            Pane::NewCq => {
                let len = self.filtered_new_cq_indices().len();
                if len == 0 {
                    return;
                }
                let next = (self.cq_cursor as isize + delta).clamp(0, (len - 1) as isize) as usize;
                self.cq_cursor = next;
                // New CQ has newest (0s) at index 0, so follow when at top
                self.cq_follow = next == 0;
            }
            Pane::MyActivity => {
                let len = self.filtered_my_indices().len();
                if len == 0 {
                    return;
                }
                let next = (self.my_cursor as isize + delta).clamp(0, (len - 1) as isize) as usize;
                self.my_cursor = next;
                self.my_follow = next == len - 1;
            }
        }
    }

    pub fn jump_top(&mut self) {
        match self.active_pane {
            Pane::BandActivity => {
                self.band_cursor = 0;
                self.band_follow = false;
            }
            Pane::NewCq => {
                self.cq_cursor = 0;
                self.cq_follow = true;
            }
            Pane::MyActivity => {
                self.my_cursor = 0;
                self.my_follow = false;
            }
        }
    }

    pub fn jump_bottom(&mut self) {
        match self.active_pane {
            Pane::BandActivity => {
                let len = self.filtered_band_indices().len();
                self.band_cursor = len.saturating_sub(1);
                self.band_follow = true;
            }
            Pane::NewCq => {
                let len = self.filtered_new_cq_indices().len();
                self.cq_cursor = len.saturating_sub(1);
                self.cq_follow = self.cq_cursor == 0;
            }
            Pane::MyActivity => {
                let len = self.filtered_my_indices().len();
                self.my_cursor = len.saturating_sub(1);
                self.my_follow = true;
            }
        }
    }

    pub fn clear_active_pane(&mut self) {
        match self.active_pane {
            Pane::BandActivity => {
                self.send(ClientCommand::Clear { window: 0 });
                self.band_activity.clear();
                self.band_cursor = 0;
                self.band_follow = true;
                self.set_toast("Cleared Band Activity", false);
            }
            Pane::MyActivity => {
                self.send(ClientCommand::Clear { window: 1 });
                self.my_activity.clear();
                self.my_cursor = 0;
                self.my_follow = true;
                self.set_toast("Cleared My Activity", false);
            }
            Pane::NewCq => {
                self.new_cq.clear();
                self.cq_cursor = 0;
                self.cq_follow = true;
                self.set_toast("Cleared New CQ roster", false);
            }
        }
    }

    pub fn clear_all_panes(&mut self) {
        self.send(ClientCommand::Clear { window: 2 });
        self.band_activity.clear();
        self.new_cq.clear();
        self.my_activity.clear();
        self.band_cursor = 0;
        self.cq_cursor = 0;
        self.my_cursor = 0;
        self.band_follow = true;
        self.cq_follow = true;
        self.my_follow = true;
        self.set_toast("Cleared all panes", false);
    }

    pub fn selected_item(&self) -> Option<&ActivityItem> {
        match self.active_pane {
            Pane::BandActivity => {
                let indices = self.filtered_band_indices();
                let real_idx = *indices.get(self.band_cursor)?;
                self.band_activity.get(real_idx)
            }
            Pane::NewCq => {
                let indices = self.filtered_new_cq_indices();
                let real_idx = *indices.get(self.cq_cursor)?;
                self.new_cq.get(real_idx)
            }
            Pane::MyActivity => {
                let indices = self.filtered_my_indices();
                let real_idx = *indices.get(self.my_cursor)?;
                self.my_activity.get(real_idx)
            }
        }
    }

    pub fn reply_selected(&mut self, shift: bool) {
        let Some(item) = self.selected_item().cloned() else {
            self.set_toast("No decode selected", true);
            return;
        };
        let Some(raw) = item.raw_for_reply() else {
            self.set_toast("Cannot reply to your own TX line", true);
            return;
        };
        let label = item
            .tx_call
            .as_deref()
            .unwrap_or(item.message.as_str())
            .to_string();
        self.send(ClientCommand::Reply {
            raw: raw.to_string(),
            shift,
            ctrl: false,
            enable_tx: true,
        });
        self.set_toast(
            format!(
                "Replying to {label} ({} Hz{})",
                item.df,
                if shift { ", Shift=move TX" } else { "" }
            ),
            false,
        );
    }

    pub fn auto_clear_tx_df(&mut self) {
        let cutoff = Instant::now() - Duration::from_secs(120);
        let freqs: Vec<u32> = self
            .band_activity
            .iter()
            .rev()
            .take(120)
            .filter(|i| i.arrived_at >= cutoff && i.df >= 250 && i.df <= 2750)
            .map(|i| i.df)
            .collect();

        let best = find_clear_tx_df(&freqs, 300, 2700);
        self.send(ClientCommand::SetTxDf { df: best });
        self.set_toast(format!("Auto clear TX DF -> {best} Hz"), false);
    }

    pub fn nudge_tx_df(&mut self, delta: i32) {
        let cur = if self.status.tx_df == 0 {
            1500
        } else {
            self.status.tx_df as i32
        };
        let next = (cur + delta).clamp(200, 3000) as u32;
        self.send(ClientCommand::SetTxDf { df: next });
        self.set_toast(format!("TX DF -> {next} Hz"), false);
    }

    pub fn open_band_picker(&mut self) {
        let current = self
            .bands
            .iter()
            .position(|b| b.label.eq_ignore_ascii_case(&self.status.band))
            .unwrap_or(0);
        self.modal = Some(Modal::BandPicker {
            selected: current,
            freq_input: String::new(),
        });
    }

    pub fn submit_manual_freq(&mut self, raw: &str) -> bool {
        if let Some(hz) = parse_frequency_input(raw) {
            self.send(ClientCommand::SetFreq { freq: hz });
            self.set_toast(
                format!("QSY -> {:.4} MHz", hz as f64 / 1_000_000.0),
                false,
            );
            true
        } else {
            self.set_toast(format!("Invalid frequency: {raw}"), true);
            false
        }
    }

    pub fn reload_logbook_from_disk(&mut self) {
        self.logbook.reload_all_adif();
        self.recompute_flags();
        self.rebuild_new_cq();
    }

    pub fn open_logbook_viewer(&mut self) {
        let mut docs = Vec::new();
        for path in &self.logbook.loaded_adif_paths {
            if let Ok(doc) = AdifDocument::load(path) {
                docs.push(doc);
            }
        }
        if docs.is_empty() {
            self.set_toast("No ADIF log files loaded yet (press A to add one)", true);
            return;
        }
        let mut state = LogbookViewState {
            docs,
            entries: Vec::new(),
            selected: 0,
            scroll_offset: 0,
            search: String::new(),
            search_focused: false,
            editing: None,
            confirm_delete: false,
        };
        state.rebuild_entries();
        self.search_focused = false;
        self.modal = Some(Modal::Logbook(state));
    }

    pub fn open_edit_tx(&mut self, slot: u8) {
        let current = self
            .status
            .tx_messages
            .get((slot.saturating_sub(1)) as usize)
            .cloned()
            .unwrap_or_default();
        self.modal = Some(Modal::EditTx {
            slot,
            input: TextInput::new(current),
        });
    }

    pub fn adjust_left_pct(&mut self, delta: i16) {
        self.left_pct = (self.left_pct as i16 + delta).clamp(20, 78) as u16;
    }

    pub fn adjust_right_top_pct(&mut self, delta: i16) {
        self.right_top_pct = (self.right_top_pct as i16 + delta).clamp(20, 80) as u16;
    }

    pub fn reset_layout(&mut self) {
        self.left_pct = 45;
        self.right_top_pct = 55;
        self.set_toast("Layout reset (45% / 55%)", false);
    }

    pub fn handle_mouse_drag(&mut self, col: u16, row: u16) {
        let Some(target) = self.dragging else {
            return;
        };
        match target {
            DragTarget::VerticalSplit => {
                if self.panes_area.width > 10 {
                    let rel = col.saturating_sub(self.panes_area.x) as u32;
                    let pct = ((rel * 100) / self.panes_area.width as u32) as u16;
                    self.left_pct = pct.clamp(20, 78);
                }
            }
            DragTarget::HorizontalSplit => {
                if self.panes_area.height > 6 {
                    let rel = row.saturating_sub(self.panes_area.y) as u32;
                    let pct = ((rel * 100) / self.panes_area.height as u32) as u16;
                    self.right_top_pct = pct.clamp(20, 80);
                }
            }
        }
    }

    pub fn handle_mouse_up(&mut self) {
        self.dragging = None;
    }

    pub fn handle_mouse_click(&mut self, col: u16, row: u16) {
        if self.modal.is_some() {
            return;
        }
        // Check if user grabbed the vertical or horizontal pane divider border
        if contains(self.panes_area, col, row) {
            if self.right_col_x > 0 && col.abs_diff(self.right_col_x) <= 1 {
                self.dragging = Some(DragTarget::VerticalSplit);
                return;
            }
            if col >= self.right_col_x
                && self.right_split_y > 0
                && row.abs_diff(self.right_split_y) <= 1
            {
                self.dragging = Some(DragTarget::HorizontalSplit);
                return;
            }
        }
        let now = Instant::now();
        if contains(self.band_list_area, col, row) {
            self.active_pane = Pane::BandActivity;
            let rel = (row - self.band_list_area.y) as usize;
            if let Some(Some(idx)) = self.band_visible_rows.get(rel).copied() {
                let len = self.filtered_band_indices().len();
                if idx < len {
                    let is_double = self.last_click.map_or(false, |(p, i, t)| {
                        p == Pane::BandActivity
                            && i == idx
                            && now.duration_since(t) <= Duration::from_millis(450)
                    });
                    self.band_cursor = idx;
                    self.band_follow = idx == len - 1;
                    if is_double {
                        self.last_click = None;
                        self.reply_selected(true);
                    } else {
                        self.last_click = Some((Pane::BandActivity, idx, now));
                    }
                }
            }
        } else if contains(self.cq_list_area, col, row) {
            self.active_pane = Pane::NewCq;
            self.last_right_pane = Pane::NewCq;
            let rel = (row - self.cq_list_area.y) as usize;
            let idx = self.cq_scroll_offset + rel;
            let len = self.filtered_new_cq_indices().len();
            if idx < len {
                let is_double = self.last_click.map_or(false, |(p, i, t)| {
                    p == Pane::NewCq
                        && i == idx
                        && now.duration_since(t) <= Duration::from_millis(450)
                });
                self.cq_cursor = idx;
                self.cq_follow = idx == 0;
                if is_double {
                    self.last_click = None;
                    self.reply_selected(true);
                } else {
                    self.last_click = Some((Pane::NewCq, idx, now));
                }
            }
        } else if contains(self.my_list_area, col, row) {
            self.active_pane = Pane::MyActivity;
            self.last_right_pane = Pane::MyActivity;
            let rel = (row - self.my_list_area.y) as usize;
            let idx = self.my_scroll_offset + rel;
            let len = self.filtered_my_indices().len();
            if idx < len {
                let is_double = self.last_click.map_or(false, |(p, i, t)| {
                    p == Pane::MyActivity
                        && i == idx
                        && now.duration_since(t) <= Duration::from_millis(450)
                });
                self.my_cursor = idx;
                self.my_follow = idx == len - 1;
                if is_double {
                    self.last_click = None;
                    self.reply_selected(true);
                } else {
                    self.last_click = Some((Pane::MyActivity, idx, now));
                }
            }
        }
    }

    pub fn handle_mouse_scroll(&mut self, col: u16, row: u16, delta: isize) {
        if self.modal.is_some() {
            return;
        }
        if contains(self.band_list_area, col, row) {
            self.active_pane = Pane::BandActivity;
            self.move_cursor(delta);
        } else if contains(self.cq_list_area, col, row) {
            self.active_pane = Pane::NewCq;
            self.move_cursor(delta);
        } else if contains(self.my_list_area, col, row) {
            self.active_pane = Pane::MyActivity;
            self.move_cursor(delta);
        }
    }
}

fn estimate_replay_instant(time_str: &str, tr_period: u32) -> Instant {
    let Some(slot_secs) = parse_hhmmss_secs(time_str) else {
        return Instant::now();
    };
    let now_utc = Utc::now();
    let now_secs = now_utc.num_seconds_from_midnight() as i64;
    // Decode finishes at the end of its TR slot (slot_secs + tr_period)
    let decode_secs = (slot_secs as i64 + tr_period as i64) % 86_400;
    let mut diff = now_secs - decode_secs;
    if diff < -43_200 {
        diff += 86_400;
    } else if diff > 43_200 {
        diff -= 86_400;
    }
    let age = diff.max(0) as u64;
    Instant::now()
        .checked_sub(Duration::from_secs(age))
        .unwrap_or_else(Instant::now)
}

fn parse_hhmmss_secs(t: &str) -> Option<u32> {
    if t.len() == 6 {
        let hh: u32 = t[0..2].parse().ok()?;
        let mm: u32 = t[2..4].parse().ok()?;
        let ss: u32 = t[4..6].parse().ok()?;
        Some(hh * 3600 + mm * 60 + ss)
    } else if t.len() == 4 {
        let hh: u32 = t[0..2].parse().ok()?;
        let mm: u32 = t[2..4].parse().ok()?;
        Some(hh * 3600 + mm * 60)
    } else {
        None
    }
}

fn contains(r: Rect, col: u16, row: u16) -> bool {
    col >= r.x && col < r.x.saturating_add(r.width) && row >= r.y && row < r.y.saturating_add(r.height)
}

pub fn find_clear_tx_df(occupied: &[u32], min_hz: u32, max_hz: u32) -> u32 {
    if occupied.is_empty() {
        return 1500;
    }
    let mut pts: Vec<u32> = occupied
        .iter()
        .copied()
        .filter(|&f| f >= min_hz && f <= max_hz)
        .collect();
    pts.push(min_hz);
    pts.push(max_hz);
    pts.sort_unstable();
    pts.dedup();

    let mut best_gap = 0u32;
    let mut best_mid = 1500u32;
    for w in pts.windows(2) {
        let gap = w[1].saturating_sub(w[0]);
        if gap > best_gap {
            best_gap = gap;
            best_mid = (w[0] + w[1]) / 2;
        }
    }
    ((best_mid + 5) / 10 * 10).clamp(min_hz, max_hz)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_clear_tx_df() {
        let occupied = vec![400, 600, 800, 1000, 2200, 2400];
        let best = find_clear_tx_df(&occupied, 300, 2700);
        assert_eq!(best, 1600);
    }

    #[test]
    fn test_new_cq_sorted_by_age_asc_and_0s_first() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(tx, None, vec![], None, None, 115200);
        app.status.my_call = "BG0XXX".to_string();
        app.status.my_grid = "OM91".to_string();
        app.status.band = "20m".to_string();
        app.status.mode = "FT8".to_string();

        // JA1ABC worked on 20m FT8 -> excluded
        app.logbook.mark_worked("JA1ABC", "20m", "FT8");
        // K1XYZ worked on 20m CW -> included!
        app.logbook.mark_worked("K1XYZ", "20m", "CW");

        // Push older item manually
        app.push_decode(DecodePayload {
            is_new: true,
            time: "045445".to_string(),
            snr: -5,
            dt: 0.1,
            df: 1200,
            mode: "~".to_string(),
            message: "CQ VJ6X OF78".to_string(),
            raw: "045445  -5  0.1 1200 ~  CQ VJ6X OF78".to_string(),
            low_confidence: false,
            off_air: false,
        });
        // Age VJ6X by 14s
        app.new_cq[0].arrived_at = Instant::now() - Duration::from_secs(14);

        // Push brand-new item -> should have age 0s and sort to TOP (index 0)!
        app.push_decode(DecodePayload {
            is_new: true,
            time: "045500".to_string(),
            snr: -16,
            dt: 0.1,
            df: 1400,
            mode: "~".to_string(),
            message: "CQ BD8ENX OM20".to_string(),
            raw: "045500 -16  0.1 1400 ~  CQ BD8ENX OM20".to_string(),
            low_confidence: false,
            off_air: false,
        });
        // Push worked 20m FT8 item -> ignored
        app.push_decode(DecodePayload {
            is_new: true,
            time: "045500".to_string(),
            snr: -2,
            dt: 0.1,
            df: 1500,
            mode: "~".to_string(),
            message: "CQ JA1ABC PM95".to_string(),
            raw: "045500  -2  0.1 1500 ~  CQ JA1ABC PM95".to_string(),
            low_confidence: false,
            off_air: false,
        });

        let calls: Vec<&str> = app
            .new_cq
            .iter()
            .filter_map(|i| i.tx_call.as_deref())
            .collect();
        assert_eq!(calls, vec!["BD8ENX", "VJ6X"]);
        assert_eq!(app.new_cq[0].age_secs(), 0);
        assert!(app.new_cq[1].age_secs() >= 14);
    }

    #[test]
    fn test_my_activity_routing() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(tx, None, vec![], None, None, 115200);
        app.status.my_call = "BG0XXX".to_string();
        app.status.dx_call = "JA1ABC".to_string();
        app.status.rx_df = 1500;

        app.push_decode(DecodePayload {
            is_new: true,
            time: "045445".to_string(),
            snr: -10,
            dt: 0.1,
            df: 1200,
            mode: "~".to_string(),
            message: "CQ K1XYZ FN42".to_string(),
            raw: "045445 -10  0.1 1200 ~  CQ K1XYZ FN42".to_string(),
            low_confidence: false,
            off_air: false,
        });
        assert_eq!(app.band_activity.len(), 1);
        assert_eq!(app.my_activity.len(), 0);

        app.push_decode(DecodePayload {
            is_new: true,
            time: "045500".to_string(),
            snr: -8,
            dt: 0.2,
            df: 1800,
            mode: "~".to_string(),
            message: "BG0XXX JA1ABC -12".to_string(),
            raw: "045500  -8  0.2 1800 ~  BG0XXX JA1ABC -12".to_string(),
            low_confidence: false,
            off_air: false,
        });
        assert_eq!(app.band_activity.len(), 2);
        assert_eq!(app.my_activity.len(), 1);
        assert!(app.my_activity[0].is_for_me);
    }

    #[test]
    fn test_lookup_session_grid_from_band_activity() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(tx, None, vec![], None, None, 115200);
        app.status.band = "20m".to_string();
        app.status.mode = "FT8".to_string();

        app.push_decode(DecodePayload {
            is_new: true,
            time: "045445".to_string(),
            snr: -12,
            dt: 0.1,
            df: 1300,
            mode: "~".to_string(),
            message: "CQ JA1ABC PM95".to_string(),
            raw: "045445 -12  0.1 1300 ~  CQ JA1ABC PM95".to_string(),
            low_confidence: false,
            off_air: false,
        });
        assert_eq!(app.lookup_session_grid("ja1abc").as_deref(), Some("PM95"));

        // Even after clearing Band Activity, session cache retains the grid
        app.band_activity.clear();
        assert_eq!(app.lookup_session_grid("JA1ABC").as_deref(), Some("PM95"));
    }

    #[test]
    fn test_text_input_word_jump() {
        let mut inp = TextInput::new("CQ DX BD4WMQ OM91");
        assert_eq!(inp.cursor, 17);
        inp.move_word_left();
        assert_eq!(inp.cursor, 13); // before OM91
        inp.move_word_left();
        assert_eq!(inp.cursor, 6); // before BD4WMQ
        inp.move_word_right();
        assert_eq!(inp.cursor, 13); // before OM91
        inp.move_word_right();
        assert_eq!(inp.cursor, 17); // end
    }
}
