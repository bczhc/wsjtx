use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Default)]
pub struct Logbook {
    pub worked_calls: HashSet<String>,
    pub worked_call_band: HashSet<(String, String)>,
    pub exact_calls: HashMap<String, String>,
    pub prefixes: HashMap<String, String>,
    pub max_prefix_len: usize,
}

impl Logbook {
    pub fn load_adif(&mut self, path: &Path) -> usize {
        let Ok(content) = fs::read_to_string(path) else {
            return 0;
        };
        self.parse_adif_str(&content)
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

        while i < bytes.len() {
            if bytes[i] != b'<' {
                i += 1;
                continue;
            }
            let Some(close_rel) = bytes[i + 1..].iter().position(|&b| b == b'>') else {
                break;
            };
            let tag_str = &body[i + 1..i + 1 + close_rel];
            i = i + 1 + close_rel + 1;

            let mut parts = tag_str.split(':');
            let field = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            if field == "eor" {
                if !cur_call.is_empty() {
                    let call = normalize_call(&cur_call);
                    let band = cur_band.trim().to_ascii_lowercase();
                    self.worked_calls.insert(call.clone());
                    if !band.is_empty() {
                        self.worked_call_band.insert((call, band));
                    }
                    added += 1;
                }
                cur_call.clear();
                cur_band.clear();
                continue;
            }

            let len: usize = parts
                .next()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            let end = (i + len).min(bytes.len());
            let val = &body[i..end];
            i = end;

            match field.as_str() {
                "call" => cur_call = val.trim().to_string(),
                "band" => cur_band = val.trim().to_string(),
                _ => {}
            }
        }
        added
    }

    pub fn mark_worked(&mut self, call: &str, band: &str) {
        let c = normalize_call(call);
        if c.is_empty() {
            return;
        }
        self.worked_calls.insert(c.clone());
        let b = band.trim().to_ascii_lowercase();
        if !b.is_empty() {
            self.worked_call_band.insert((c, b));
        }
    }

    pub fn is_worked_on_band(&self, call: &str, band: &str) -> bool {
        let c = normalize_call(call);
        let b = band.trim().to_ascii_lowercase();
        if !b.is_empty() && self.worked_call_band.contains(&(c.clone(), b)) {
            return true;
        }
        false
    }

    pub fn is_worked_any(&self, call: &str) -> bool {
        self.worked_calls.contains(&normalize_call(call))
    }

    pub fn load_cty(&mut self, path: &Path) -> usize {
        let Ok(content) = fs::read_to_string(path) else {
            return 0;
        };
        self.parse_cty_str(&content)
    }

    pub fn parse_cty_str(&mut self, content: &str) -> usize {
        let mut current_entity: Option<String> = None;
        let mut count = 0usize;

        for raw_line in content.lines() {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            if !line.starts_with(' ') && !line.starts_with('\t') {
                // Header line: "Entity Name:CQ:ITU:Cont:Lat:Lon:TZ:PrimaryPrefix:"
                if let Some(colon) = line.find(':') {
                    let entity = line[..colon].trim().to_string();
                    current_entity = Some(entity);
                    count += 1;
                }
            } else if let Some(ref entity) = current_entity {
                let cleaned = line.trim().trim_end_matches(';');
                for token in cleaned.split(',') {
                    let tok = token.trim();
                    if tok.is_empty() {
                        continue;
                    }
                    // Strip trailing overrides like (25)[45]<lat/lon>{cont}~tz~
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

    pub fn lookup_country(&self, call: &str) -> Option<&str> {
        let c = normalize_call(call);
        if c.is_empty() {
            return None;
        }
        if let Some(e) = self.exact_calls.get(&c) {
            return Some(e.as_str());
        }

        // For compound callsigns like "JA1/BG0XXX" or "BG0XXX/P", pick the prefix-bearing part
        let lookup_part = if let Some((left, right)) = c.split_once('/') {
            // Common suffixes like /P, /M, /MM, /AM, /QRP, /R, /0..9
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
                return Some(e.as_str());
            }
        }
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
            // Handle "CQ DX CALL GRID", "CQ POTA CALL GRID", "CQ 123 CALL GRID"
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
    if matches!(c.as_str(), "RRR" | "RR73" | "CQDX" | "POTA" | "SOTA" | "TEST") {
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
    fn test_adif_parse() {
        let adif = r#"
WSJT-X ADIF Export<eoh>
<call:6>JA1ABC <gridsquare:4>PM95 <mode:3>FT8 <band:3>20m <eor>
<CALL:5>K1XYZ<BAND:3>40M<EOR>
"#;
        let mut lb = Logbook::default();
        assert_eq!(lb.parse_adif_str(adif), 2);
        assert!(lb.is_worked_on_band("ja1abc", "20m"));
        assert!(!lb.is_worked_on_band("JA1ABC", "40m"));
        assert!(lb.is_worked_on_band("K1XYZ", "40m"));
        assert!(lb.is_worked_any("K1XYZ"));
    }

    #[test]
    fn test_cty_lookup() {
        let cty = r#"
Japan:                    25:  45:  AS:   35.68:  -139.77:   -9.0:  JA:
    7J,7K,7L,7M,7N,8J,8K,8L,8M,8N,JA,JE,JF,JG,JH,JI,JJ,JK,JL,JM,JN,JO,JP,JQ,JR,JS,=7J1YAJ(25)[45];
China:                    24:  44:  AS:   39.92:  -116.40:   -8.0:  BY:
    3H,3I,3J,3K,3L,3M,3N,3O,3P,3Q,3R,3S,3T,3U,B0,B1,B2,B3,B4,B5,B6,B7,B8,B9,BA,BD,BG,BH,BI,BJ,BL,BM,BO,BP,BQ,BR,BS,BT,BU,BV,BW,BX,BY,BZ;
"#;
        let mut lb = Logbook::default();
        assert_eq!(lb.parse_cty_str(cty), 2);
        assert_eq!(lb.lookup_country("JA1ABC"), Some("Japan"));
        assert_eq!(lb.lookup_country("BG0XXX/P"), Some("China"));
        assert_eq!(lb.lookup_country("JA1/BG0XXX"), Some("Japan"));
    }

    #[test]
    fn test_extract_and_mentions() {
        assert_eq!(extract_tx_call("CQ JA1ABC PM95").as_deref(), Some("JA1ABC"));
        assert_eq!(
            extract_tx_call("CQ DX VK2ZZZ QF56").as_deref(),
            Some("VK2ZZZ")
        );
        assert_eq!(
            extract_tx_call("BG0XXX <K1ABC/P> -12").as_deref(),
            Some("K1ABC/P")
        );
        assert!(mentions_call("BG0XXX JA1ABC -12", "BG0XXX"));
        assert!(!mentions_call("BG0XXX JA1ABC -12", "BG0X"));
    }
}
