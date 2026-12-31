//! What a project of code brings along for KiCad alone: its file of design
//! rules, `kicad.kicad_dru`, and in `kicad.toml` how much each of KiCad's
//! checks counts and what of their findings is meant to be so.
//!
//! ```toml
//! [board]                      # `error`, `warning` or `ignore`
//! silk_overlap = "ignore"
//!
//! [schematic]
//! pin_to_pin = "error"
//!
//! [[excluded]]
//! check = "courtyards_overlap"
//! of = ["J1", "U3"]            # the parts and nets that it is about
//! why = "The shield goes over the connector"
//! ```

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The rules, in KiCad's own language.
pub const RULES: &str = cw_lang::ast::KICAD_RULES;
pub const SETTINGS: &str = "kicad.toml";

type Severities = BTreeMap<String, String>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub board: Severities,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub schematic: Severities,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded: Vec<Excluded>,
}

/// A finding that is meant to be so.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Excluded {
    pub check: String,
    /// The parts and nets that it is about; empty for all findings of the
    /// check that are about none.
    #[serde(default)]
    pub of: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Carried {
    /// The text of the rules.
    pub rules: Option<String>,
    pub settings: Settings,
}

impl Carried {
    /// What the project in `folder` has.
    pub fn of(folder: &Path) -> Result<Self, String> {
        let read = |name: &str| match std::fs::read_to_string(folder.join(name)) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("Cannot read {name}: {error}")),
        };
        let settings: Settings = match read(SETTINGS)? {
            Some(text) => toml::from_str(&text).map_err(|error| format!("{SETTINGS}: {}", error.message()))?,
            None => Settings::default(),
        };
        for (check, severity) in settings.board.iter().chain(&settings.schematic) {
            if !["error", "warning", "ignore"].contains(&severity.as_str()) {
                return Err(format!("{SETTINGS}: `{check}` is `error`, `warning` or `ignore`, not `{severity}`"));
            }
        }
        Ok(Self { rules: read(RULES)?, settings })
    }

    /// Writes it to the project in `folder`.
    pub fn write(&self, folder: &Path) -> Result<(), String> {
        let write = |name: &str, text: &str| {
            std::fs::write(folder.join(name), text).map_err(|error| format!("Cannot write {name}: {error}"))
        };
        if let Some(rules) = &self.rules {
            write(RULES, rules)?;
        }
        if self.settings != Settings::default() {
            let text = toml::to_string_pretty(&self.settings).map_err(|error| error.to_string())?;
            write(SETTINGS, &format!("# How much KiCad's checks count, for `check --kicad` and `export`.\n\n{text}"))?;
        }
        Ok(())
    }

    /// How many rules there are.
    pub fn count(&self) -> usize {
        let lines = self.rules.iter().flat_map(|text| text.lines());
        lines.filter(|line| !line.trim_start().starts_with('#')).map(|line| line.matches("(rule ").count()).sum()
    }

    /// Takes the rules of a `.kicad_dru`, or those and the severities of a
    /// `.kicad_pro`, into the project in `folder`, in the place of those it
    /// has. Returns what it took, for people.
    pub fn import(from: &Path, folder: &Path) -> Result<String, String> {
        let shown = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let read = |path: &Path| match std::fs::read_to_string(path) {
            Ok(text) => Ok(text),
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        };
        let mut found = Self::default();
        if from.extension().is_some_and(|extension| extension == "kicad_pro") {
            let project = serde_json::from_str(&read(from)?).map_err(|error| format!("{shown}: {error}"))?;
            found.severities(&project);
            let beside = from.with_extension("kicad_dru");
            found.rules = beside.is_file().then(|| read(&beside)).transpose()?;
        } else {
            found.rules = Some(read(from)?);
        }
        let rules = found.count();
        let severities = found.settings.board.len() + found.settings.schematic.len();
        if rules + severities == 0 {
            return Err(format!("{shown} has no design rules, and no severities other than KiCad's usual ones"));
        }
        let mut ours = Self::of(folder)?;
        // What was not found stays, and so do the exclusions.
        let rules_too = if rules > 0 { found.rules } else { None };
        ours.rules = rules_too;
        if severities > 0 {
            (ours.settings.board, ours.settings.schematic) = (found.settings.board, found.settings.schematic);
            ours.write(folder)?;
        } else {
            Self { rules: ours.rules, settings: Settings::default() }.write(folder)?;
        }
        let some = |count: usize, one: &str, more: &str| match count {
            0 => None,
            1 => Some(format!("1 {one}")),
            _ => Some(format!("{count} {more}")),
        };
        let took = [some(rules, "rule", "rules"), some(severities, "severity", "severities")];
        Ok(format!("Imported {} from {shown}", took.into_iter().flatten().collect::<Vec<_>>().join(" and ")))
    }

    /// Whether a finding about these parts and nets is meant to be so.
    pub fn excludes(&self, check: &str, about: &[String]) -> bool {
        let same = |of: &[String]| of.iter().all(|one| about.contains(one)) && about.iter().all(|one| of.contains(one));
        self.settings.excluded.iter().any(|excluded| excluded.check == check && same(&excluded.of))
    }

    /// Puts the severities into the settings of a KiCad project.
    pub(crate) fn settle(&self, project: &mut Value) {
        let severities = |of: &Severities| of.iter().map(|(check, severity)| (check.clone(), severity.clone().into())).collect();
        if !self.settings.board.is_empty() {
            project["board"]["design_settings"]["rule_severities"] = Value::Object(severities(&self.settings.board));
        }
        if !self.settings.schematic.is_empty() {
            project["erc"]["rule_severities"] = Value::Object(severities(&self.settings.schematic));
        }
    }

    /// The severities in the settings of a KiCad project that are not those
    /// that KiCad begins with.
    pub(crate) fn severities(&mut self, project: &Value) {
        let read = |said: &Value, usual: &[(&str, &[&str])]| -> Severities {
            let of = |check: &str| usual.iter().find(|usual| usual.1.contains(&check)).map_or("error", |usual| usual.0);
            let said = said.as_object().into_iter().flatten();
            let said = said.filter_map(|(check, severity)| Some((check.clone(), severity.as_str()?.to_string())));
            said.filter(|(check, severity)| of(check) != severity && ["error", "warning", "ignore"].contains(&severity.as_str())).collect()
        };
        self.settings.board = read(&project["board"]["design_settings"]["rule_severities"], BOARD);
        self.settings.schematic = read(&project["erc"]["rule_severities"], SCHEMATIC);
    }
}

/// What is no error with KiCad's own severities.
const BOARD: &[(&str, &[&str])] = &[
    ("warning", &[
        "connection_width", "copper_sliver", "duplicate_footprints", "extra_footprint", "footprint_symbol_field_mismatch",
        "footprint_symbol_mismatch", "hole_to_hole", "holes_co_located", "isolated_copper", "lib_footprint_issues",
        "lib_footprint_mismatch", "mirrored_text_on_front_layer", "missing_footprint", "missing_tuning_profile",
        "net_conflict", "nonmirrored_text_on_back_layer", "padstack", "silk_edge_clearance", "silk_over_copper",
        "silk_overlap", "text_height", "text_thickness", "track_dangling", "track_not_centered_on_via", "track_on_post_machined_layer",
        "tuning_profile_track_geometries", "unresolved_variable", "via_dangling",
    ]),
    ("ignore", &[
        "footprint_filters_mismatch", "footprint_type_mismatch", "missing_courtyard", "npth_inside_courtyard",
        "pth_inside_courtyard",
    ]),
];
const SCHEMATIC: &[(&str, &[&str])] = &[
    ("warning", &[
        "endpoint_off_grid", "field_name_whitespace", "footprint_link_issues", "global_label_dangling", "isolated_pin_label",
        "label_multiple_wires", "lib_symbol_issues", "lib_symbol_mismatch", "missing_bidi_pin", "missing_input_pin",
        "missing_unit", "multiple_net_names", "net_not_bus_member", "no_connect_connected", "no_connect_dangling",
        "pin_to_pin", "same_local_global_label", "similar_label_and_power", "similar_labels", "similar_power", "stacked_pin_name",
        "unconnected_wire_endpoint",
    ]),
    ("ignore", &["footprint_filter", "four_way_junction", "ground_pin_not_ground", "simulation_model_issue", "single_global_label"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_of_another_project_are_taken() {
        let dir = std::env::temp_dir().join(format!("cw-carried-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let ours = Carried {
            rules: Some("(version 1)\n(rule old)\n".into()),
            settings: Settings { excluded: vec![Excluded { check: "clearance".into(), ..Excluded::default() }], ..Settings::default() },
        };
        ours.write(&dir).unwrap();
        let from = dir.join("amp.kicad_pro");
        std::fs::write(&from, "{}").unwrap();
        assert!(Carried::import(&from, &dir).unwrap_err().contains("no design rules"));
        // Severities alone leave the rules as they are.
        std::fs::write(&from, r#"{"erc":{"rule_severities":{"pin_to_pin":"error"}}}"#).unwrap();
        assert_eq!(Carried::import(&from, &dir).unwrap(), "Imported 1 severity from amp.kicad_pro");
        assert_eq!(Carried::of(&dir).unwrap().rules, ours.rules);
        std::fs::write(dir.join("amp.kicad_dru"), "(version 1)\n# (rule no)\n(rule a)\n(rule b)\n").unwrap();
        assert_eq!(Carried::import(&from, &dir).unwrap(), "Imported 2 rules and 1 severity from amp.kicad_pro");
        let now = Carried::of(&dir).unwrap();
        assert!(now.count() == 2 && now.settings.excluded.len() == 1 && now.settings.schematic["pin_to_pin"] == "error");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_project_carries_is_written_and_read() {
        let dir = std::env::temp_dir().join(format!("cw-carried-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(Carried::of(&dir).unwrap(), Carried::default());
        let project = serde_json::json!({
            "board": { "design_settings": { "rule_severities": { "clearance": "error", "silk_overlap": "ignore" } } },
            "erc": { "rule_severities": { "pin_to_pin": "warning", "wire_dangling": "warning" } },
        });
        let mut carried = Carried { rules: Some("(version 1)\n".into()), ..Carried::default() };
        carried.severities(&project);
        let excluded = Excluded { check: "courtyards_overlap".into(), of: vec!["J1".into(), "U3".into()], why: "so".into() };
        carried.settings.excluded.push(excluded);
        carried.write(&dir).unwrap();
        assert_eq!(Carried::of(&dir).unwrap(), carried);
        // Only what is not as KiCad has it anyway.
        assert_eq!(carried.settings.board.keys().collect::<Vec<_>>(), ["silk_overlap"]);
        assert_eq!(carried.settings.schematic.keys().collect::<Vec<_>>(), ["wire_dangling"]);
        let about = |names: [&str; 2]| names.map(String::from);
        assert!(carried.excludes("courtyards_overlap", &about(["U3", "J1"])));
        assert!(!carried.excludes("courtyards_overlap", &about(["U3", "J2"])) && !carried.excludes("clearance", &about(["U3", "J1"])));
        let mut settings = serde_json::json!({ "board": { "design_settings": {} } });
        carried.settle(&mut settings);
        assert_eq!(settings["board"]["design_settings"]["rule_severities"]["silk_overlap"], "ignore");
        std::fs::write(dir.join(SETTINGS), "[board]\nclearance = \"no\"\n").unwrap();
        assert!(Carried::of(&dir).unwrap_err().contains("`error`, `warning` or `ignore`"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
