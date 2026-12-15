//! Center/blind vocabulary copied from upstream AnteZero's `ids.json` (MIT).
//! Observations store `id + 1` with 0 meaning absent.

use std::collections::HashMap;
use std::sync::OnceLock;

const IDS_JSON: &str = include_str!("ids.json");

#[derive(Debug, Clone)]
pub struct Ids {
    pub center_by_id: HashMap<i64, String>,
    pub center: HashMap<String, i64>,
    pub blind_by_id: HashMap<i64, String>,
    pub blind: HashMap<String, i64>,
}

fn ids() -> &'static Ids {
    static IDS: OnceLock<Ids> = OnceLock::new();
    IDS.get_or_init(|| {
        let v: serde_json::Value =
            serde_json::from_str(IDS_JSON).expect("embedded ids.json is valid JSON");
        let map = |key: &str| -> HashMap<String, i64> {
            v.get(key)
                .and_then(|m| m.as_object())
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, val)| val.as_i64().map(|i| (k.clone(), i)))
                        .collect()
                })
                .unwrap_or_default()
        };
        let center = map("center");
        let blind = map("blind");
        Ids {
            center_by_id: center.iter().map(|(k, &i)| (i, k.clone())).collect(),
            center,
            blind_by_id: blind.iter().map(|(k, &i)| (i, k.clone())).collect(),
            blind,
        }
    })
}

pub fn center_key(id: i64) -> Option<&'static str> {
    ids().center_by_id.get(&id).map(String::as_str)
}

pub fn center_id(key: &str) -> Option<i64> {
    ids().center.get(key).copied()
}

pub fn blind_key(id: i64) -> Option<&'static str> {
    ids().blind_by_id.get(&id).map(String::as_str)
}

pub fn all_centers() -> &'static HashMap<String, i64> {
    &ids().center
}
