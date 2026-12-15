use std::path::Path;

use ptt_core::{Binding, DEFAULT_BINDING};
use serde::{Deserialize, Serialize};

fn default_base_url() -> String {
    "https://blaze.pl".to_string()
}

fn default_binding() -> String {
    DEFAULT_BINDING.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// Origin of the Blaze server, without a trailing slash.
    #[serde(default = "default_base_url")]
    pub base_url: String,
    /// Normalized push-to-talk token, for example `mouse:1` or `key:F8`.
    #[serde(default = "default_binding")]
    pub ptt_binding: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            base_url: default_base_url(),
            ptt_binding: default_binding(),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let mut settings = std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Settings>(&raw).ok())
            .unwrap_or_default();
        settings.normalize();
        settings
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let payload = serde_json::to_vec_pretty(self)?;
        std::fs::write(path, payload)
    }

    pub fn normalize(&mut self) {
        self.base_url = self.base_url.trim().trim_end_matches('/').to_string();
        let valid_base_url = url::Url::parse(&self.base_url).ok().filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        });
        if valid_base_url.is_none() {
            self.base_url = default_base_url();
        }
        // Persist a canonical binding token even if the file was hand-edited.
        self.ptt_binding = self.binding().as_str().to_string();
    }

    pub fn binding(&self) -> Binding {
        Binding::parse_or_default(&self.ptt_binding)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_point_at_production_and_mouse_button() {
        let settings = Settings::default();
        assert_eq!(settings.base_url, "https://blaze.pl");
        assert_eq!(settings.ptt_binding, "mouse:1");
    }

    #[test]
    fn normalize_repairs_bad_values() {
        let mut settings = Settings {
            base_url: " https://example.test/// ".to_string(),
            ptt_binding: "not a binding".to_string(),
        };
        settings.normalize();
        assert_eq!(settings.base_url, "https://example.test");
        assert_eq!(settings.ptt_binding, "mouse:1");
    }

    #[test]
    fn normalize_rejects_urls_that_cannot_be_used_as_an_origin() {
        for invalid in [
            "https://",
            "ftp://example.test",
            "https://user:pass@example.test",
            "https://example.test?tenant=1",
            "https://example.test#fragment",
        ] {
            let mut settings = Settings {
                base_url: invalid.to_string(),
                ptt_binding: "key:F8".to_string(),
            };
            settings.normalize();
            assert_eq!(settings.base_url, "https://blaze.pl", "{invalid}");
        }
    }
}
