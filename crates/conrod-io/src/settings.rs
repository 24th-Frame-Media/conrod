//! The handful of shared `conrod_core::settings::Settings` fields the VLM
//! and writer need. Not the whole settings struct -- nothing else in this
//! crate reads settings yet, and the other ~30 fields (culling thresholds,
//! detector switches, and so on) belong to code that has not moved here.

#[derive(Debug, Clone)]
pub struct Settings {
    pub vlm_provider: String,
    pub vlm_model: String,
    pub vlm_host: String,
    pub vlm_extra_hosts: String,
    pub vlm_api_key: String,
    pub anthropic_key_kind: String,
    pub vlm_services: Vec<conrod_core::settings::VlmService>,
    pub vlm_strategy: String,
    pub vlm_max_retries: u32,
    pub vlm_timeout: f64,
    pub vlm_input_edge: u32,
    pub vlm_reasoning: bool,
    pub number_min_len: usize,
    pub number_max_len: usize,
    pub read_plates: bool,
    pub read_numbers: bool,
    pub read_action: bool,
    pub scan_profile: String,
    /// `auto`, or the pack id the album reads with. Mirrors the core setting so
    /// prompt selection can resolve the same pack the run will use.
    pub vlm_pack: String,

    pub write_sidecar_for_raw: bool,
    pub overwrite_caption: bool,
    pub write_rating: bool,
    pub write_label: bool,
    pub overwrite_rating: bool,
    pub overwrite_label: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            vlm_provider: "ollama".into(),
            vlm_model: "qwen3-vl:8b-instruct-q4_K_M".into(),
            vlm_host: conrod_core::settings::DEFAULT_VLM_HOST.into(),
            vlm_extra_hosts: String::new(),
            vlm_api_key: String::new(),
            anthropic_key_kind: "auto".into(),
            vlm_services: Vec::new(),
            vlm_strategy: "least_busy".into(),
            vlm_max_retries: 4,
            vlm_timeout: 180.0,
            vlm_input_edge: 1568,
            vlm_reasoning: false,
            number_min_len: 1,
            number_max_len: 3,
            read_plates: true,
            read_numbers: true,
            read_action: true,
            scan_profile: "motorsport".into(),
            vlm_pack: conrod_core::packs::PACK_AUTO.into(),

            write_sidecar_for_raw: true,
            overwrite_caption: false,
            write_rating: true,
            write_label: true,
            overwrite_rating: false,
            overwrite_label: false,
        }
    }
}

impl Settings {
    /// Adapt the shared application settings to the IO crate's smaller API.
    /// Values are clamped before narrowing because settings files are user
    /// editable and negative integers must not wrap into huge limits.
    pub fn from_core(settings: &conrod_core::settings::Settings) -> Self {
        // The legacy single-provider fields are only ever a display fallback:
        // mirror the service that will actually answer so nothing names a
        // disabled one (the settings screen may still hold "qwen2.5vl").
        let primary = settings.enabled_vlm_service();
        Self {
            vlm_provider: primary
                .map(|s| s.provider.clone())
                .unwrap_or_else(|| settings.vlm_provider.clone()),
            vlm_model: primary
                .map(|s| s.model.clone())
                .unwrap_or_else(|| settings.vlm_model.clone()),
            vlm_host: primary
                .map(|s| s.host.clone())
                .unwrap_or_else(|| settings.vlm_host.clone()),
            vlm_extra_hosts: settings.vlm_extra_hosts.clone(),
            vlm_api_key: primary
                .map(|s| s.api_key.clone())
                .unwrap_or_else(|| settings.vlm_api_key.clone()),
            anthropic_key_kind: primary
                .map(|s| s.key_kind.clone())
                .unwrap_or_else(|| settings.anthropic_key_kind.clone()),
            vlm_services: settings.vlm_services.clone(),
            vlm_strategy: settings.vlm_strategy.clone(),
            vlm_max_retries: settings.vlm_max_retries.max(1) as u32,
            vlm_timeout: settings.vlm_timeout,
            vlm_input_edge: settings.vlm_input_edge.max(1) as u32,
            vlm_reasoning: settings.vlm_reasoning,
            number_min_len: settings.number_min_len.max(0) as usize,
            number_max_len: settings.number_max_len.max(0) as usize,
            read_plates: settings.read_plates,
            read_numbers: settings.read_numbers,
            read_action: settings.read_action,
            scan_profile: settings.scan_profile.clone(),
            vlm_pack: settings.vlm_pack.clone(),
            write_sidecar_for_raw: settings.write_sidecar_for_raw,
            overwrite_caption: settings.overwrite_caption,
            write_rating: settings.write_rating,
            write_label: settings.write_label,
            overwrite_rating: settings.overwrite_rating,
            overwrite_label: settings.overwrite_label,
        }
    }

    /// Every configured Ollama endpoint, `vlm_host` first, deduplicated.
    /// Port of `Settings.ollama_hosts` (`conrod/config.py`).
    pub fn ollama_hosts(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut hosts = Vec::new();
        for host in std::iter::once(self.vlm_host.as_str()).chain(self.vlm_extra_hosts.split(',')) {
            let host = host.trim().trim_end_matches('/');
            if !host.is_empty() && seen.insert(host.to_string()) {
                hosts.push(host.to_string());
            }
        }
        hosts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_core::settings::{Settings as Core, VlmService};

    #[test]
    fn the_first_enabled_service_names_the_model_over_legacy_fields() {
        let core = Core {
            vlm_provider: "ollama".into(),
            vlm_model: "qwen2.5vl:7b".into(),
            vlm_host: "http://legacy:11434".into(),
            vlm_services: vec![
                VlmService {
                    id: "off".into(),
                    provider: "ollama".into(),
                    model: "qwen2.5vl:7b".into(),
                    enabled: false,
                    ..VlmService::default()
                },
                VlmService {
                    id: "on".into(),
                    provider: "opencode-go".into(),
                    model: "glm-5.3-flash".into(),
                    enabled: true,
                    ..VlmService::default()
                },
            ],
            ..Core::default()
        };
        let io = Settings::from_core(&core);
        assert_eq!(io.vlm_provider, "opencode-go");
        assert_eq!(io.vlm_model, "glm-5.3-flash");
    }
}
