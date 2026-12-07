use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BandInfo {
    pub index: usize,
    pub label: String,
    pub freq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelloPayload {
    pub protocol: u32,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub app_name: String,
    #[serde(default)]
    pub log_path: String,
    #[serde(default)]
    pub data_dir: String,
    #[serde(default)]
    pub bands: Vec<BandInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StatusPayload {
    #[serde(default)]
    pub dial_freq: u64,
    #[serde(default)]
    pub band: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub my_call: String,
    #[serde(default)]
    pub my_grid: String,
    #[serde(default)]
    pub dx_call: String,
    #[serde(default)]
    pub dx_grid: String,
    #[serde(default)]
    pub report: String,
    #[serde(default)]
    pub tx_enabled: bool,
    #[serde(default)]
    pub transmitting: bool,
    #[serde(default)]
    pub decoding: bool,
    #[serde(default)]
    pub tuning: bool,
    #[serde(default)]
    pub tx_even: bool,
    #[serde(default)]
    pub hold_tx_freq: bool,
    #[serde(default)]
    pub tx_watchdog: bool,
    #[serde(default)]
    pub rx_df: u32,
    #[serde(default)]
    pub tx_df: u32,
    #[serde(default = "default_tr_period")]
    pub tr_period: u32,
    #[serde(default = "default_active_tx")]
    pub active_tx: u8,
    #[serde(default)]
    pub tx_message: String,
    #[serde(default)]
    pub tx_messages: Vec<String>,
    #[serde(default)]
    pub qso_progress: i32,
    #[serde(default)]
    pub decode_freq_low: i32,
    #[serde(default = "default_decode_high")]
    pub decode_freq_high: i32,
    #[serde(default)]
    pub log_prompt_open: bool,
    #[serde(default)]
    pub tx_power: String,
    #[serde(default)]
    pub tx_serial_device: String,
    #[serde(default)]
    pub tx_serial_error: String,
}

fn default_tr_period() -> u32 {
    15
}

fn default_active_tx() -> u8 {
    6
}

fn default_decode_high() -> i32 {
    5000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecodePayload {
    #[serde(default)]
    pub is_new: bool,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub snr: i32,
    #[serde(default)]
    pub dt: f64,
    #[serde(default)]
    pub df: u32,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub raw: String,
    #[serde(default)]
    pub low_confidence: bool,
    #[serde(default)]
    pub off_air: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TxPayload {
    #[serde(default)]
    pub is_new: bool,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub df: u32,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogPromptPayload {
    #[serde(default)]
    pub call: String,
    #[serde(default)]
    pub grid: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub freq: u64,
    #[serde(default)]
    pub rpt_sent: String,
    #[serde(default)]
    pub rpt_rcvd: String,
    #[serde(default)]
    pub tx_power: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QsoLoggedPayload {
    #[serde(default)]
    pub call: String,
    #[serde(default)]
    pub grid: String,
    #[serde(default)]
    pub band: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub freq: u64,
    #[serde(default)]
    pub rpt_sent: String,
    #[serde(default)]
    pub rpt_rcvd: String,
    #[serde(default)]
    pub tx_power: String,
    #[serde(default)]
    pub tx_serial_device: String,
    #[serde(default)]
    pub tx_serial_error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    Hello(HelloPayload),
    Status(StatusPayload),
    Decode(DecodePayload),
    Tx(TxPayload),
    LogPrompt(LogPromptPayload),
    QsoLogged(QsoLoggedPayload),
    Clear {
        #[serde(default)]
        window: u8,
    },
    Ack {
        #[serde(default)]
        cmd: String,
        #[serde(default)]
        message: String,
    },
    Error {
        #[serde(default)]
        cmd: String,
        #[serde(default)]
        message: String,
    },
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum ClientCommand {
    Snapshot,
    Reply {
        raw: String,
        shift: bool,
        ctrl: bool,
        enable_tx: bool,
    },
    EnableTx {
        enabled: bool,
    },
    HaltTx {
        auto_only: bool,
    },
    CallCq {
        enable_tx: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    SelectTx {
        slot: u8,
        now: bool,
    },
    SetTxText {
        slot: u8,
        text: String,
    },
    SetTxEven {
        even: bool,
    },
    SetHoldTx {
        hold: bool,
    },
    SetTxDf {
        df: u32,
    },
    SetRxDf {
        df: u32,
    },
    SetBand {
        index: usize,
    },
    SetFreq {
        freq: u64,
    },
    SetDecodeRange {
        low: i32,
        high: i32,
    },
    SetTxSerial {
        device: String,
        baud: u32,
    },
    LogQso {
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        call: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        grid: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rpt_sent: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rpt_rcvd: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tx_power: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        comments: Option<String>,
    },
    Tune {
        enabled: bool,
    },
    Clear {
        window: u8,
    },
}
