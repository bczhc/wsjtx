use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct EntityInfo {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Default)]
pub struct Logbook {
    pub worked_calls: HashSet<String>,
    pub worked_call_band: HashSet<(String, String)>,
    pub worked_call_band_mode: HashSet<(String, String, String)>,
    pub worked_grid_band_mode: HashSet<(String, String, String)>,
    pub worked_dxcc_band_mode: HashSet<(String, String, String)>,
    /// Keep raw (call, band, mode) records so DXCC worked set can be populated even if cty.dat loads after ADIF
    worked_records: Vec<(String, String, String)>,
    pub loaded_adif_paths: Vec<PathBuf>,
    pub total_adif_records: usize,
    pub ft8_qso_count: usize,
    seen_qsos: HashSet<(String, String, String, String, String)>,
    pub exact_calls: HashMap<String, EntityInfo>,
    pub prefixes: HashMap<String, EntityInfo>,
    pub max_prefix_len: usize,
}

impl Logbook {
    pub fn load_adif(&mut self, path: &Path) -> Result<usize, String> {
        let expanded = expand_tilde(path);
        let canonical = fs::canonicalize(&expanded).unwrap_or_else(|_| expanded.clone());
        let content = fs::read_to_string(&expanded)
            .map_err(|e| format!("Failed to read {}: {e}", expanded.display()))?;
        let added = self.parse_adif_str(&content);
        if !self.loaded_adif_paths.contains(&canonical) {
            self.loaded_adif_paths.push(canonical);
        }
        Ok(added)
    }

    pub fn reload_all_adif(&mut self) {
        let paths = self.loaded_adif_paths.clone();
        self.worked_calls.clear();
        self.worked_call_band.clear();
        self.worked_call_band_mode.clear();
        self.worked_grid_band_mode.clear();
        self.worked_dxcc_band_mode.clear();
        self.worked_records.clear();
        self.seen_qsos.clear();
        self.total_adif_records = 0;
        self.ft8_qso_count = 0;
        for path in &paths {
            if let Ok(content) = fs::read_to_string(path) {
                self.parse_adif_str(&content);
            }
        }
        self.rebuild_worked_dxcc();
    }

    pub fn parse_adif_str(&mut self, content: &str) -> usize {
        let body = if let Some(idx) = find_ascii_case_insensitive(content, "<eoh>") {
            &content[idx + 5..]
        } else {
            content
        };

        let mut added = 0usize;
        let bytes = body.as_bytes();
        let mut i = 0usize;
        let mut cur_call = String::new();
        let mut cur_band = String::new();
        let mut cur_freq = String::new();
        let mut cur_mode = String::new();
        let mut cur_submode = String::new();
        let mut cur_grid = String::new();
        let mut cur_date = String::new();
        let mut cur_time = String::new();

        while i < bytes.len() {
            if bytes[i] != b'<' {
                i += 1;
                continue;
            }
            let Some(close_rel) = bytes[i + 1..].iter().position(|&b| b == b'>') else {
                break;
            };
            let tag_start = i + 1;
            let tag_end = i + 1 + close_rel;
            let tag_str = body.get(tag_start..tag_end).unwrap_or("");
            i = tag_end + 1;

            let mut parts = tag_str.split(':');
            let field = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            if field == "eor" {
                if !cur_call.is_empty() {
                    let call = normalize_call(&cur_call);
                    let mut band = cur_band.trim().to_ascii_lowercase();
                    if band.is_empty() && !cur_freq.is_empty() {
                        if let Ok(mhz) = cur_freq.trim().parse::<f64>() {
                            if let Some(b) = freq_mhz_to_band(mhz) {
                                band = b.to_string();
                            }
                        }
                    }
                    let mode = normalize_mode(&cur_mode, &cur_submode);
                    let grid4 = normalize_grid4(&cur_grid);
                    let time_hm = cur_time.trim().get(..4).unwrap_or(cur_time.trim()).to_string();
                    let date_key = cur_date.trim().to_string();

                    let is_unique = if !date_key.is_empty() || !time_hm.is_empty() {
                        self.seen_qsos.insert((
                            call.clone(),
                            date_key,
                            time_hm,
                            band.clone(),
                            mode.clone(),
                        ))
                    } else {
                        true
                    };

                    self.mark_worked_full(&call, &band, &mode, grid4.as_deref());
                    if is_unique {
                        self.total_adif_records += 1;
                        if mode == "ft8" {
                            self.ft8_qso_count += 1;
                        }
                        added += 1;
                    }
                }
                cur_call.clear();
                cur_band.clear();
                cur_freq.clear();
                cur_mode.clear();
                cur_submode.clear();
                cur_grid.clear();
                cur_date.clear();
                cur_time.clear();
                continue;
            }

            let len: usize = parts
                .next()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            let mut end = (i + len).min(bytes.len());
            while end < bytes.len() && !body.is_char_boundary(end) {
                end += 1;
            }
            let val = if body.is_char_boundary(i) && body.is_char_boundary(end) {
                &body[i..end]
            } else {
                ""
            };
            i = end;

            match field.as_str() {
                "call" => cur_call = val.trim().to_string(),
                "band" => cur_band = val.trim().to_string(),
                "freq" => cur_freq = val.trim().to_string(),
                "mode" => cur_mode = val.trim().to_string(),
                "submode" => cur_submode = val.trim().to_string(),
                "gridsquare" => cur_grid = val.trim().to_string(),
                "qso_date" => cur_date = val.trim().to_string(),
                "time_on" => cur_time = val.trim().to_string(),
                _ => {}
            }
        }
        added
    }

    pub fn record_live_qso(&mut self, call: &str, band: &str, mode: &str, grid: Option<&str>) {
        self.mark_worked_full(call, band, mode, grid);
        let c = normalize_call(call);
        let b = band.trim().to_ascii_lowercase();
        let m = normalize_mode(mode, "");
        let now = chrono::Utc::now();
        let date_key = now.format("%Y%m%d").to_string();
        let time_hm = now.format("%H%M").to_string();
        if self.seen_qsos.insert((c, date_key, time_hm, b, m.clone())) {
            self.total_adif_records += 1;
            if m == "ft8" {
                self.ft8_qso_count += 1;
            }
        }
    }

    #[allow(dead_code)]
    pub fn mark_worked(&mut self, call: &str, band: &str, mode: &str) {
        self.mark_worked_full(call, band, mode, None);
    }

    pub fn mark_worked_full(&mut self, call: &str, band: &str, mode: &str, grid: Option<&str>) {
        let c = normalize_call(call);
        if c.is_empty() {
            return;
        }
        self.worked_calls.insert(c.clone());
        let b = band.trim().to_ascii_lowercase();
        let m = normalize_mode(mode, "");
        if !b.is_empty() {
            self.worked_call_band.insert((c.clone(), b.clone()));
            if !m.is_empty() {
                self.worked_call_band_mode
                    .insert((c.clone(), b.clone(), m.clone()));
                if let Some(g4) = grid.and_then(normalize_grid4) {
                    self.worked_grid_band_mode
                        .insert((g4, b.clone(), m.clone()));
                }
                if let Some(ent) = self.lookup_entity(&c) {
                    let name = ent.name.clone();
                    self.worked_dxcc_band_mode
                        .insert((name, b.clone(), m.clone()));
                }
                self.worked_records.push((c, b, m));
            }
        }
    }

    pub fn is_worked_on_band_mode(&self, call: &str, band: &str, mode: &str) -> bool {
        let c = normalize_call(call);
        let b = band.trim().to_ascii_lowercase();
        let m = normalize_mode(mode, "");
        if c.is_empty() || b.is_empty() {
            return false;
        }
        if !m.is_empty() {
            self.worked_call_band_mode.contains(&(c, b, m))
        } else {
            self.worked_call_band.contains(&(c, b))
        }
    }

    pub fn is_grid_worked_on_band_mode(&self, grid: &str, band: &str, mode: &str) -> bool {
        let Some(g4) = normalize_grid4(grid) else {
            return false;
        };
        let b = band.trim().to_ascii_lowercase();
        let m = normalize_mode(mode, "");
        !b.is_empty() && !m.is_empty() && self.worked_grid_band_mode.contains(&(g4, b, m))
    }

    pub fn is_dxcc_worked_on_band_mode(&self, dxcc: &str, band: &str, mode: &str) -> bool {
        let b = band.trim().to_ascii_lowercase();
        let m = normalize_mode(mode, "");
        !dxcc.is_empty()
            && !b.is_empty()
            && !m.is_empty()
            && self
                .worked_dxcc_band_mode
                .contains(&(dxcc.to_string(), b, m))
    }

    #[allow(dead_code)]
    pub fn is_worked_on_band(&self, call: &str, band: &str) -> bool {
        let c = normalize_call(call);
        let b = band.trim().to_ascii_lowercase();
        !b.is_empty() && self.worked_call_band.contains(&(c, b))
    }

    pub fn is_worked_any(&self, call: &str) -> bool {
        self.worked_calls.contains(&normalize_call(call))
    }

    pub fn load_cty(&mut self, path: &Path) -> usize {
        let Ok(content) = fs::read_to_string(expand_tilde(path)) else {
            return 0;
        };
        let n = self.parse_cty_str(&content);
        if n > 0 {
            self.rebuild_worked_dxcc();
        }
        n
    }

    fn rebuild_worked_dxcc(&mut self) {
        self.worked_dxcc_band_mode.clear();
        for (call, band, mode) in &self.worked_records {
            if let Some(ent) = self.lookup_entity(call) {
                self.worked_dxcc_band_mode
                    .insert((ent.name.clone(), band.clone(), mode.clone()));
            }
        }
    }

    pub fn parse_cty_str(&mut self, content: &str) -> usize {
        let mut current_entity: Option<EntityInfo> = None;
        let mut count = 0usize;

        for raw_line in content.lines() {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            if !line.starts_with(' ') && !line.starts_with('\t') {
                // Header: Entity Name:CQ:ITU:Cont:Lat:Lon(W+):TZ:PrimaryPrefix:
                let fields: Vec<&str> = line.split(':').collect();
                if fields.len() >= 6 {
                    let name = fields[0].trim().to_string();
                    let lat = fields[4].trim().parse::<f64>().unwrap_or(0.0);
                    // cty.dat uses positive for West, negative for East -> negate for standard East+
                    let lon = -fields[5].trim().parse::<f64>().unwrap_or(0.0);
                    current_entity = Some(EntityInfo { name, lat, lon });
                    count += 1;
                }
            } else if let Some(ref entity) = current_entity {
                let cleaned = line.trim().trim_end_matches(';');
                for token in cleaned.split(',') {
                    let tok = token.trim();
                    if tok.is_empty() {
                        continue;
                    }
                    let key_end = tok
                        .find(|c| matches!(c, '(' | '[' | '<' | '{' | '~'))
                        .unwrap_or(tok.len());
                    let key = tok[..key_end].trim().to_ascii_uppercase();
                    if key.is_empty() {
                        continue;
                    }
                    if let Some(exact) = key.strip_prefix('=') {
                        self.exact_calls.insert(exact.to_string(), entity.clone());
                    } else {
                        self.max_prefix_len = self.max_prefix_len.max(key.len());
                        self.prefixes.insert(key, entity.clone());
                    }
                }
            }
        }
        count
    }

    pub fn lookup_entity(&self, call: &str) -> Option<&EntityInfo> {
        let c = normalize_call(call);
        if c.is_empty() {
            return None;
        }
        if let Some(e) = self.exact_calls.get(&c) {
            return Some(e);
        }

        let lookup_part = if let Some((left, right)) = c.split_once('/') {
            let right_is_suffix = matches!(right, "P" | "M" | "MM" | "AM" | "QRP" | "R" | "LH")
                || (right.len() == 1 && right.chars().all(|ch| ch.is_ascii_alphanumeric()));
            if right_is_suffix {
                left
            } else if left.len() <= right.len() {
                left
            } else {
                right
            }
        } else {
            c.as_str()
        };

        let max_len = lookup_part.len().min(self.max_prefix_len.max(1));
        for len in (1..=max_len).rev() {
            if let Some(e) = self.prefixes.get(&lookup_part[..len]) {
                return Some(e);
            }
        }
        None
    }

    pub fn lookup_country(&self, call: &str) -> Option<&str> {
        self.lookup_entity(call).map(|e| e.name.as_str())
    }
}

pub fn expand_tilde(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    path.to_path_buf()
}

pub fn normalize_mode(mode: &str, submode: &str) -> String {
    let sub = submode.trim();
    if !sub.is_empty() {
        return sub.to_ascii_lowercase();
    }
    mode.trim().to_ascii_lowercase()
}

pub fn normalize_grid4(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_uppercase();
    if s.len() < 4 {
        return None;
    }
    let b = s.as_bytes();
    if (b'A'..=b'R').contains(&b[0])
        && (b'A'..=b'R').contains(&b[1])
        && b[2].is_ascii_digit()
        && b[3].is_ascii_digit()
    {
        Some(s[..4].to_string())
    } else {
        None
    }
}

pub fn grid_to_latlon(grid: &str) -> Option<(f64, f64)> {
    let s = grid.trim().to_ascii_uppercase();
    let b = s.as_bytes();
    if b.len() < 4 {
        return None;
    }
    if !(b'A'..=b'R').contains(&b[0])
        || !(b'A'..=b'R').contains(&b[1])
        || !b[2].is_ascii_digit()
        || !b[3].is_ascii_digit()
    {
        return None;
    }
    let mut lon = (b[0] - b'A') as f64 * 20.0 + (b[2] - b'0') as f64 * 2.0 - 180.0;
    let mut lat = (b[1] - b'A') as f64 * 10.0 + (b[3] - b'0') as f64 * 1.0 - 90.0;

    if b.len() >= 6 && (b'A'..=b'X').contains(&b[4]) && (b'A'..=b'X').contains(&b[5]) {
        lon += (b[4] - b'A') as f64 * (2.0 / 24.0) + (1.0 / 24.0);
        lat += (b[5] - b'A') as f64 * (1.0 / 24.0) + (0.5 / 24.0);
    } else {
        lon += 1.0;
        lat += 0.5;
    }
    Some((lat, lon))
}

pub fn distance_km_and_azimuth(lat1_deg: f64, lon1_deg: f64, lat2_deg: f64, lon2_deg: f64) -> (u32, u16) {
    let lat1 = lat1_deg.to_radians();
    let lat2 = lat2_deg.to_radians();
    let dlat = (lat2_deg - lat1_deg).to_radians();
    let dlon = (lon2_deg - lon1_deg).to_radians();

    let a = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().atan2((1.0 - a).max(0.0).sqrt());
    let dist_km = (6371.0 * c).round() as u32;

    let y = dlon.sin() * lat2.cos();
    let x = lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dlon.cos();
    let mut brg = y.atan2(x).to_degrees();
    if brg < 0.0 {
        brg += 360.0;
    }
    let azim = (brg.round() as u16) % 360;
    (dist_km, azim)
}

pub fn azimuth_arrow(deg: u16) -> &'static str {
    match ((deg + 22) % 360) / 45 {
        0 => "↑",
        1 => "↗",
        2 => "→",
        3 => "↘",
        4 => "↓",
        5 => "↙",
        6 => "←",
        _ => "↖",
    }
}

pub fn extract_calling(msg: &str) -> String {
    let words: Vec<&str> = msg.split_whitespace().collect();
    if words.is_empty() {
        return String::new();
    }
    let first = words[0];
    if first == "CQ" {
        if words.len() >= 3 && !looks_like_callsign(words[1]) && looks_like_callsign(words[2]) {
            return format!("CQ {}", words[1]);
        }
        return "CQ".to_string();
    }
    if first == "QRZ" || first == "CQDX" {
        return first.to_string();
    }
    first.to_string()
}

pub fn extract_grid(msg: &str) -> Option<String> {
    let words: Vec<&str> = msg.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    // In FT8 messages, the grid square is typically the final token (excluding RR73)
    for &w in words.iter().rev() {
        let up = w.to_ascii_uppercase();
        if up == "RR73" {
            continue;
        }
        if let Some(g4) = normalize_grid4(&up) {
            if up.len() == 4 || up.len() == 6 {
                return Some(g4);
            }
        }
    }
    None
}

pub fn freq_mhz_to_band(mhz: f64) -> Option<&'static str> {
    match mhz {
        f if (0.135..=0.138).contains(&f) => Some("2200m"),
        f if (0.472..=0.479).contains(&f) => Some("630m"),
        f if (1.8..=2.0).contains(&f) => Some("160m"),
        f if (3.5..=4.0).contains(&f) => Some("80m"),
        f if (5.0..=5.5).contains(&f) => Some("60m"),
        f if (7.0..=7.3).contains(&f) => Some("40m"),
        f if (10.1..=10.15).contains(&f) => Some("30m"),
        f if (14.0..=14.35).contains(&f) => Some("20m"),
        f if (18.068..=18.168).contains(&f) => Some("17m"),
        f if (21.0..=21.45).contains(&f) => Some("15m"),
        f if (24.89..=24.99).contains(&f) => Some("12m"),
        f if (28.0..=29.7).contains(&f) => Some("10m"),
        f if (50.0..=54.0).contains(&f) => Some("6m"),
        f if (70.0..=71.0).contains(&f) => Some("4m"),
        f if (144.0..=148.0).contains(&f) => Some("2m"),
        f if (420.0..=450.0).contains(&f) => Some("70cm"),
        _ => None,
    }
}

pub fn parse_frequency_input(raw: &str) -> Option<u64> {
    let s = raw.trim().to_ascii_lowercase().replace([' ', ','], "");
    if s.is_empty() {
        return None;
    }
    let (num_str, explicit_mult) = if let Some(n) = s.strip_suffix("mhz") {
        (n, Some(1_000_000.0))
    } else if let Some(n) = s.strip_suffix("khz") {
        (n, Some(1_000.0))
    } else if let Some(n) = s.strip_suffix("hz") {
        (n, Some(1.0))
    } else {
        (s.as_str(), None)
    };

    let val: f64 = num_str.parse().ok()?;
    if !val.is_finite() || val <= 0.0 {
        return None;
    }

    let hz = if let Some(mult) = explicit_mult {
        (val * mult).round()
    } else if num_str.contains('.') {
        if val < 1000.0 {
            (val * 1_000_000.0).round()
        } else {
            (val * 1_000.0).round()
        }
    } else if val < 1000.0 {
        (val * 1_000_000.0).round()
    } else if val < 500_000.0 {
        (val * 1_000.0).round()
    } else {
        val.round()
    };

    if hz >= 100_000.0 && hz <= 250_000_000_000.0 {
        Some(hz as u64)
    } else {
        None
    }
}

pub fn normalize_call(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c| matches!(c, '<' | '>'))
        .to_ascii_uppercase()
}

pub fn is_cq_message(msg: &str) -> bool {
    let mut it = msg.split_whitespace();
    matches!(it.next(), Some("CQ" | "QRZ" | "CQDX"))
}

pub fn extract_tx_call(msg: &str) -> Option<String> {
    let words: Vec<&str> = msg.split_whitespace().collect();
    if words.is_empty() {
        return None;
    }

    let first = words[0];
    if first == "CQ" || first == "QRZ" || first == "CQDX" {
        if words.len() >= 3 {
            let w1 = words[1];
            let w2 = words[2];
            if !looks_like_callsign(w1) && looks_like_callsign(w2) {
                return Some(normalize_call(w2));
            }
        }
        if words.len() >= 2 && looks_like_callsign(words[1]) {
            return Some(normalize_call(words[1]));
        }
        return None;
    }

    if first == "DE" && words.len() >= 2 && looks_like_callsign(words[1]) {
        return Some(normalize_call(words[1]));
    }

    if words.len() >= 2 {
        let candidate = normalize_call(words[1]);
        if looks_like_callsign(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn looks_like_callsign(tok: &str) -> bool {
    let c = normalize_call(tok);
    if c.len() < 3 || c.len() > 14 {
        return false;
    }
    if matches!(
        c.as_str(),
        "RRR" | "RR73" | "CQDX" | "POTA" | "SOTA" | "TEST"
    ) {
        return false;
    }
    let has_digit = c.chars().any(|ch| ch.is_ascii_digit());
    let has_alpha = c.chars().any(|ch| ch.is_ascii_alphabetic());
    let all_valid = c
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '/');
    has_digit && has_alpha && all_valid && !looks_like_grid(&c)
}

fn looks_like_grid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 4
        && b[0].is_ascii_uppercase()
        && b[1].is_ascii_uppercase()
        && b[2].is_ascii_digit()
        && b[3].is_ascii_digit()
}

pub fn mentions_call(msg: &str, call: &str) -> bool {
    let target = normalize_call(call);
    if target.len() < 3 {
        return false;
    }
    msg.split_whitespace().any(|w| {
        let nw = normalize_call(w);
        nw == target || nw.split('/').any(|part| part == target)
    })
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    h.windows(n.len())
        .position(|w| w.eq_ignore_ascii_case(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_adif_parse_band_mode() {
        let adif = r#"
WSJT-X ADIF Export<eoh>
<call:6>JA1ABC <gridsquare:4>PM95 <mode:3>FT8 <band:3>20m <eor>
<CALL:5>K1XYZ<MODE:4>MFSK<SUBMODE:3>FT4<FREQ:6>14.080<EOR>
<CALL:6>VK2ZZZ<MODE:2>CW<BAND:3>20m<EOR>
"#;
        let mut lb = Logbook::default();
        assert_eq!(lb.parse_adif_str(adif), 3);
        assert_eq!(lb.ft8_qso_count, 1);
        assert_eq!(lb.total_adif_records, 3);
        assert!(lb.is_worked_on_band_mode("ja1abc", "20m", "FT8"));
        assert!(lb.is_grid_worked_on_band_mode("PM95", "20m", "FT8"));
        assert!(!lb.is_grid_worked_on_band_mode("OM20", "20m", "FT8"));
        assert!(!lb.is_worked_on_band_mode("JA1ABC", "40m", "FT8"));
        assert!(lb.is_worked_on_band_mode("K1XYZ", "20m", "FT4"));
        assert!(!lb.is_worked_on_band_mode("K1XYZ", "20m", "FT8"));
        assert!(!lb.is_worked_on_band_mode("VK2ZZZ", "20m", "FT8"));
    }

    #[test]
    fn test_grid_dist_azimuth() {
        let (lat1, lon1) = grid_to_latlon("OM91").unwrap();
        let (lat2, lon2) = grid_to_latlon("OM20").unwrap();
        let (dist_km, azim) = distance_km_and_azimuth(lat1, lon1, lat2, lon2);
        assert!((1200..=1500).contains(&dist_km), "dist={dist_km}");
        assert!((260..=275).contains(&azim), "azim={azim}");
        assert_eq!(azimuth_arrow(azim), "←");

        let (lat3, lon3) = grid_to_latlon("OF78").unwrap();
        let (dist_aus, azim_aus) = distance_km_and_azimuth(lat1, lon1, lat3, lon3);
        assert!((6500..=7500).contains(&dist_aus), "dist_aus={dist_aus}");
        assert!((180..=190).contains(&azim_aus), "azim_aus={azim_aus}");
        assert_eq!(azimuth_arrow(azim_aus), "↓");
    }

    #[test]
    fn test_parse_frequency_input() {
        assert_eq!(parse_frequency_input("14.074"), Some(14_074_000));
        assert_eq!(parse_frequency_input("14.074MHz"), Some(14_074_000));
        assert_eq!(parse_frequency_input("7074"), Some(7_074_000));
        assert_eq!(parse_frequency_input("7074.5"), Some(7_074_500));
        assert_eq!(parse_frequency_input("14074000"), Some(14_074_000));
        assert_eq!(parse_frequency_input("50.313"), Some(50_313_000));
        assert_eq!(parse_frequency_input("abc"), None);
    }

    #[test]
    fn test_cty_lookup() {
        let cty = r#"
Japan:                    25:  45:  AS:   35.68:  -139.77:   -9.0:  JA:
    7J,7K,7L,7M,7N,8J,8K,8L,8M,8N,JA,JE,JF,JG,JH,JI,JJ,JK,JL,JM,JN,JO,JP,JQ,JR,JS,=7J1YAJ(25)[45];
China:                    24:  44:  AS:   36.00:  -102.00:   -8.0:  BY:
    3H,3I,3J,3K,3L,3M,3N,3O,3P,3Q,3R,3S,3T,3U,B0,B1,B2,B3,B4,B5,B6,B7,B8,B9,BA,BD,BG,BH,BI,BJ,BL,BM,BO,BP,BQ,BR,BS,BT,BU,BV,BW,BX,BY,BZ;
"#;
        let mut lb = Logbook::default();
        assert_eq!(lb.parse_cty_str(cty), 2);
        let jp = lb.lookup_entity("JA1ABC").unwrap();
        assert_eq!(jp.name, "Japan");
        assert!((jp.lon - 139.77).abs() < 0.01);
        assert_eq!(lb.lookup_country("BG0XXX/P"), Some("China"));
        assert_eq!(lb.lookup_country("JA1/BG0XXX"), Some("Japan"));
    }

    #[test]
    fn test_extract_calling_and_grid() {
        assert_eq!(extract_calling("CQ BD8ENX OM20"), "CQ");
        assert_eq!(extract_calling("CQ DX VJ6X OF78"), "CQ DX");
        assert_eq!(extract_grid("CQ BD8ENX OM20").as_deref(), Some("OM20"));
        assert_eq!(extract_grid("BG0XXX JA1ABC RR73"), None);
    }
}
