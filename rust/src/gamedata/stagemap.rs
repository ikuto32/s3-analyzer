//! Stage drawings for the dashboard's map panel: `data/stage/stages.json` (written by
//! `tools/stage_maps.py` from Sunfish(まんぼう)'s top-down plans under `data/stage/`) maps a
//! stat.ink stage key to the drawing of every rule (all share one framing) and the two spawn
//! points on it. Positions come from the stage models (crate::position) in drawing pixels.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StageMap {
    pub key: String,
    pub name: String,
    /// path relative to the project root (the parent of the data directory)
    pub file: String,
    pub width: u32,
    pub height: u32,
    /// pixel coordinates of the two spawn symbols, left one first
    pub spawns: Vec<[f64; 2]>,
    #[serde(default)]
    pub score: Vec<f64>,
    /// drawing per rule key (nawabari, area, yagura, hoko, asari), same framing as `file`
    #[serde(default)]
    pub rules: HashMap<String, String>,
    /// bounding box of the stage on the drawing (x0, y0, x1, y1), without title and range table
    #[serde(default)]
    pub content: Option<[f64; 4]>,
    /// spawns per rule key when they differ from `spawns` (some stages move them in ranked modes)
    #[serde(default)]
    pub rule_spawns: HashMap<String, Vec<[f64; 2]>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StageMaps {
    pub stages: Vec<StageMap>,
}

impl StageMaps {
    pub fn load() -> StageMaps {
        crate::config::read_data_json("stage/stages.json").unwrap_or_default()
    }

    pub fn get(&self, key: &str) -> Option<&StageMap> {
        self.stages.iter().find(|s| s.key == key)
    }
}

impl StageMap {
    /// The two spawns on the drawing of `rule` (the Turf War ones when the rule has none of its own).
    pub fn spawns_for(&self, rule: Option<&str>) -> &[[f64; 2]] {
        rule.and_then(|r| self.rule_spawns.get(r)).filter(|v| v.len() == 2).map(|v| v.as_slice()).unwrap_or(&self.spawns)
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawns_for_prefers_the_rules_own_spawns() {
        let mut m = StageMap {
            key: "manta".into(),
            name: "マンタマリア号".into(),
            file: "x.jpg".into(),
            width: 3508,
            height: 2481,
            spawns: vec![[208.0, 1570.0], [3300.0, 912.0]],
            score: vec![1.0, 1.0],
            rules: HashMap::new(),
            content: None,
            rule_spawns: HashMap::new(),
        };
        m.rule_spawns.insert("hoko".into(), vec![[206.0, 1352.0], [3301.0, 1128.0]]);
        m.rule_spawns.insert("broken".into(), vec![[1.0, 2.0]]);
        assert_eq!(m.spawns_for(Some("hoko"))[0], [206.0, 1352.0]);
        assert_eq!(m.spawns_for(Some("nawabari"))[0], [208.0, 1570.0]);
        assert_eq!(m.spawns_for(None)[1], [3300.0, 912.0]);
        // an incomplete entry falls back to the Turf War spawns
        assert_eq!(m.spawns_for(Some("broken")).len(), 2);
    }
}
