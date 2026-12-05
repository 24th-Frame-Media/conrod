//! The two sizes of the built-in models on the engine side: what the Settings
//! card and the setup wizard show, the install id of one size, and removing
//! the size that is not in use to free disk space.
//!
//! The choice itself is pure and lives in [`conrod_core::model_size`]; disk
//! truth is [`conrod_core::models`]. Installing goes through the ordinary
//! verified, resumable install queue (`install_models` with `size:<model>:<size>`).

use conrod_core::model_size::{self, ModelSize, SizeChoice, SizedModel, Variant};
use conrod_core::models;
use conrod_core::settings::Settings;
use conrod_io::assets;
use serde_json::{json, Value};

/// The install id and progress row of one size: `size:spotter:small`.
pub fn row_id(model: SizedModel, size: ModelSize) -> String {
    format!("size:{}:{}", model.id(), size.word())
}

/// [`row_id`] read back; anything else is `None`.
pub fn parse_row_id(id: &str) -> Option<(SizedModel, ModelSize)> {
    let mut parts = id.strip_prefix("size:")?.split(':');
    let model = SizedModel::parse(parts.next()?)?;
    let size = ModelSize::parse(parts.next()?)?;
    parts.next().is_none().then_some((model, size))
}

/// Whether one of a variant's files is on disk, found through that size's
/// own pointer role.
fn file_present(variant: &Variant, name: &str) -> bool {
    let role = if name == variant.weights {
        variant.weights_role
    } else {
        variant.mmproj_role
    };
    models::find_role(role, name).is_some()
}

/// The size a model uses on this PC now.
fn in_use(model: SizedModel) -> ModelSize {
    match model {
        SizedModel::Spotter => models::current_size(model),
        SizedModel::Decider => crate::decider::service().size(),
    }
}

/// Free video memory as if none of Conrod's own models were loaded: the
/// question is what fits this card, not what fits beside a running model.
fn free_for_choice(free: Option<u64>) -> Option<u64> {
    let ours: u64 = SizedModel::ALL
        .into_iter()
        .filter_map(|model| models::held_size(model).map(|size| model.variant(size).vram_bytes))
        .sum();
    free.map(|free| free.saturating_add(ours))
}

/// One model's sizes, for the Settings card and the wizard: which is on this
/// PC, which is in use, which this card would pick, and each one's costs.
pub fn model_json(model: SizedModel, choice: SizeChoice, free: Option<u64>) -> Value {
    let installed = |size: ModelSize| models::size_installed(model, size);
    let any = ModelSize::ALL.into_iter().any(installed);
    let active = any.then(|| in_use(model));
    let options: Vec<Value> = model
        .variants()
        .iter()
        .map(|variant| {
            json!({
                "size": variant.size.word(),
                "installed": installed(variant.size),
                "downloadBytes": variant.download_bytes(),
                "missingBytes": variant.missing_bytes(|name| file_present(variant, name)),
                "vramBytes": variant.vram_bytes,
                "fits": free.map(|free| variant.vram_bytes <= free),
                "progressId": row_id(model, variant.size),
            })
        })
        .collect();
    let recommended = model_size::install_choice(model, SizeChoice::Auto, free);
    let install = model_size::install_choice(model, choice, free);
    json!({
        "id": model.id(),
        "active": active.map(ModelSize::word),
        "recommended": recommended.map(ModelSize::word),
        "install": install.map(ModelSize::word),
        "options": options,
    })
}

/// The `sizes` object of `models_status`: the setting, the free memory it was
/// judged against, and both models.
pub fn snapshot(settings: &Settings) -> Value {
    let choice = SizeChoice::parse(&settings.model_size);
    let free = free_for_choice(conrod_decider::vram::query().map(|gpu| gpu.free));
    json!({
        "choice": choice.word(),
        "freeBytes": free,
        "spotter": model_json(SizedModel::Spotter, choice, free),
        "decider": model_json(SizedModel::Decider, choice, free),
    })
}

/// Why one size may not be removed now, in plain words, or `None`.
pub fn removal_refused(
    other_installed: bool,
    in_use: ModelSize,
    size: ModelSize,
) -> Option<&'static str> {
    if !other_installed {
        Some("This is the only size on this PC. Download the other size first.")
    } else if in_use == size {
        Some("This size is in use. Choose the other size first, then remove this one.")
    } else {
        None
    }
}

/// The files removing `size` deletes: its own, never one the other size uses
/// (the Spotter's two sizes share a projector).
pub fn files_to_remove(model: SizedModel, size: ModelSize) -> Vec<&'static str> {
    let keep = model.variant(size.other()).files();
    model
        .variant(size)
        .files()
        .into_iter()
        .filter(|file| !keep.contains(file))
        .collect()
}

/// Remove one size from this PC to free disk space ("Remove the other size").
/// Nothing is ever deleted automatically when the setting changes; only this.
pub fn remove(model: SizedModel, size: ModelSize) -> Result<Value, String> {
    let other = models::size_installed(model, size.other());
    if let Some(why) = removal_refused(other, in_use(model), size) {
        return Err(why.to_string());
    }
    let variant = model.variant(size);
    let removed = files_to_remove(model, size);
    let manifest = assets::manifest();
    for name in &removed {
        match manifest.iter().find(|asset| asset.id() == *name) {
            Some(asset) => assets::remove_asset(asset)?,
            None => {
                let dir = conrod_core::settings::data_root().join("models");
                let _ = std::fs::remove_file(dir.join(name));
            }
        }
    }
    // A newer build an update installed for this size goes too.
    let mut roles = vec![variant.weights_role];
    if removed.contains(&variant.mmproj) {
        roles.push(variant.mmproj_role);
    }
    crate::updates::forget_roles(&roles);
    Ok(json!({"model": model.id(), "size": size.word(), "removed": removed}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_install_id_names_one_size_of_one_model() {
        for model in SizedModel::ALL {
            for size in ModelSize::ALL {
                let id = row_id(model, size);
                assert_eq!(parse_row_id(&id), Some((model, size)), "{id}");
            }
        }
        assert_eq!(
            row_id(SizedModel::Spotter, ModelSize::Small),
            "size:spotter:small"
        );
        for bad in [
            "size:spotter",
            "size:vision:best",
            "size:decider:huge",
            "pack:vehicles",
        ] {
            assert_eq!(parse_row_id(bad), None, "{bad}");
        }
        assert_eq!(parse_row_id("size:decider:best:extra"), None);
    }

    #[test]
    fn removing_a_size_keeps_the_shared_projector_and_the_size_in_use() {
        let spotter = files_to_remove(SizedModel::Spotter, ModelSize::Small);
        assert_eq!(spotter, vec![models::SPOTTER_SMALL]);
        let spotter = files_to_remove(SizedModel::Spotter, ModelSize::Best);
        assert_eq!(spotter, vec![models::SPOTTER]);
        let decider = files_to_remove(SizedModel::Decider, ModelSize::Small);
        assert_eq!(
            decider,
            vec![models::DECIDER_SMALL, models::DECIDER_SMALL_MMPROJ]
        );
        use ModelSize::{Best, Small};
        assert!(removal_refused(true, Best, Small).is_none());
        assert!(removal_refused(true, Best, Best)
            .unwrap()
            .contains("in use"));
        assert!(removal_refused(false, Best, Small)
            .unwrap()
            .contains("only size"));
        for why in [
            removal_refused(true, Small, Small),
            removal_refused(false, Best, Small),
        ] {
            assert!(!why.unwrap().contains('\u{2014}'), "no em dashes");
        }
    }
}
