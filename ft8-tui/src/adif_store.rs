use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AdifRecord {
    pub fields: Vec<(String, String)>,
}

impl AdifRecord {
    pub fn get(&self, name: &str) -> &str {
        self.fields
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }

    pub fn set(&mut self, name: &str, value: &str) {
        if let Some((_, existing)) = self
            .fields
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
        {
            *existing = value.to_string();
        } else if !value.is_empty() {
            self.fields.push((name.to_string(), value.to_string()));
        }
    }

    pub fn to_adif_line(&self) -> String {
        let mut out = String::new();
        for (k, v) in &self.fields {
            out.push_str(&format!("<{}:{}>{} ", k, v.len(), v));
        }
        out.push_str("<eor>");
        out
    }

    pub fn call(&self) -> &str {
        self.get("call")
    }
    pub fn grid(&self) -> &str {
        self.get("gridsquare")
    }
    pub fn band(&self) -> &str {
        self.get("band")
    }
    pub fn mode(&self) -> &str {
        let sub = self.get("submode");
        if !sub.is_empty() {
            sub
        } else {
            self.get("mode")
        }
    }
    pub fn freq(&self) -> &str {
        self.get("freq")
    }
    pub fn rst_sent(&self) -> &str {
        self.get("rst_sent")
    }
    pub fn rst_rcvd(&self) -> &str {
        self.get("rst_rcvd")
    }
    pub fn tx_pwr(&self) -> &str {
        self.get("tx_pwr")
    }
    pub fn date(&self) -> &str {
        self.get("qso_date")
    }
    pub fn time(&self) -> &str {
        self.get("time_on")
    }
    pub fn comment(&self) -> &str {
        self.get("comment")
    }
}

#[derive(Debug, Clone)]
pub struct AdifDocument {
    pub path: PathBuf,
    pub header: String,
    pub records: Vec<AdifRecord>,
}

impl AdifDocument {
    pub fn load(path: &Path) -> Result<Self, String> {
        let content = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        Ok(Self::parse(path.to_path_buf(), &content))
    }

    pub fn parse(path: PathBuf, content: &str) -> Self {
        let (header, body) = if let Some(idx) = find_ascii_case_insensitive(content, "<eoh>") {
            let eoh_end = idx + 5;
            (content[..eoh_end].to_string(), &content[eoh_end..])
        } else {
            ("ADIF Export\n<eoh>".to_string(), content)
        };

        let mut records = Vec::new();
        let bytes = body.as_bytes();
        let mut i = 0usize;
        let mut cur_fields: Vec<(String, String)> = Vec::new();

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
            let raw_name = parts.next().unwrap_or("").trim();
            if raw_name.eq_ignore_ascii_case("eor") {
                if !cur_fields.is_empty() {
                    records.push(AdifRecord {
                        fields: std::mem::take(&mut cur_fields),
                    });
                }
                continue;
            }
            if raw_name.is_empty() {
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
            cur_fields.push((raw_name.to_string(), val.to_string()));
        }

        Self {
            path,
            header,
            records,
        }
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        out.push_str(self.header.trim_end());
        out.push('\n');
        for rec in &self.records {
            out.push_str(&rec.to_adif_line());
            out.push('\n');
        }
        out
    }

    pub fn save_atomic(&self) -> Result<(), String> {
        let data = self.serialize();
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("wsjtx_log.adi");
        let tmp_path = parent.join(format!(".{file_name}.ft8tui.tmp"));

        let mut f = File::create(&tmp_path)
            .map_err(|e| format!("Failed to create temp file {}: {e}", tmp_path.display()))?;
        f.write_all(data.as_bytes())
            .map_err(|e| format!("Failed to write temp file: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("Failed to sync temp file: {e}"))?;
        drop(f);

        fs::rename(&tmp_path, &self.path)
            .map_err(|e| format!("Failed to replace {}: {e}", self.path.display()))?;
        Ok(())
    }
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
    fn test_lossless_adif_edit_roundtrip() {
        let sample = "ADIF Export\n<adif_ver:5>3.1.1\n<eoh>\n\
<call:6>DV4ZAR <gridsquare:4>PK13 <mode:3>FT8 <rst_sent:0> <rst_rcvd:0> <qso_date:8>20261206 <time_on:6>053900 <band:3>15m <station_callsign:6>BD4WMQ <tx_pwr:3>100 <eor>\n";
        let mut doc = AdifDocument::parse(PathBuf::from("test.adi"), sample);
        assert_eq!(doc.records.len(), 1);
        assert_eq!(doc.records[0].call(), "DV4ZAR");
        assert_eq!(doc.records[0].rst_sent(), "");

        doc.records[0].set("rst_sent", "-11");
        doc.records[0].set("rst_rcvd", "-08");
        doc.records[0].set("comment", "fixed");

        let serialized = doc.serialize();
        let reparsed = AdifDocument::parse(PathBuf::from("test.adi"), &serialized);
        assert_eq!(reparsed.records.len(), 1);
        assert_eq!(reparsed.records[0].rst_sent(), "-11");
        assert_eq!(reparsed.records[0].rst_rcvd(), "-08");
        assert_eq!(reparsed.records[0].comment(), "fixed");
        // Untouched fields must be preserved losslessly!
        assert_eq!(reparsed.records[0].get("station_callsign"), "BD4WMQ");
        assert_eq!(reparsed.records[0].tx_pwr(), "100");
    }
}
