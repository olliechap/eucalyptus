//! A local crash report with symbol names.
//! There is no crash-rate metric and nothing is uploaded.

#![forbid(unsafe_code)]

use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalReport {
    pub message: String,
    pub symbols: Vec<String>,
}

impl LocalReport {
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut body = format!(
            "eucalyptus local crash report\n{}\nsymbols:\n",
            self.message
        );
        for symbol in &self.symbols {
            body.push_str(symbol);
            body.push('\n');
        }
        std::fs::write(path, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_writes_symbols_and_has_no_rate() {
        let report = LocalReport {
            message: "stopped".into(),
            symbols: vec!["euc_kernel::step".into()],
        };
        let path = std::env::temp_dir().join(format!("euc-telemetry-{}.txt", std::process::id()));
        report.write(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("stopped"));
        assert!(text.contains("euc_kernel::step"));
        assert!(!text.contains("99.5"));
        let _ = std::fs::remove_file(path);
    }
}
