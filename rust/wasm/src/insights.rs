//! The win/loss analysis in the browser (`s3::insights`): the player's own stat.ink export is read
//! here, in the page's worker, and never leaves the browser. What the analysis needs from
//! everyone else's battles comes with the site: one file per band of X power
//! (`data/models/statink/`, made by `s3 stats global` from stat.ink's public archive), holding
//! models and averages and no single battle.

use wasm_bindgen::prelude::*;

use s3::insights::{self, BandModel, GlobalIndex};
use s3::statink3::{self, Keys, MyBattle, Table};

/// A player's stat.ink export, read.
#[wasm_bindgen]
pub struct MyExport {
    table: Table,
    my: Vec<MyBattle>,
}

#[wasm_bindgen]
impl MyExport {
    /// `bytes`: the export as stat.ink gives it (`statink-<name>.json.gz`: one battle's JSON per
    /// line, gzip), or the same lines unpacked.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<MyExport, JsError> {
        let mut keys = Keys::default();
        let mut my = statink3::parse_my_export(bytes, &mut keys).map_err(|e| JsError::new(&e.to_string()))?;
        if my.iter().all(|b| b.uuid.is_empty()) {
            return Err(JsError::new("no battles of a stat.ink export in this file"));
        }
        let table = statink3::my_table(&mut my, &keys);
        Ok(MyExport { table, my })
    }

    /// `{"battles", "ranked", "band": [lo, hi], "first", "last"}`: all the battles, those the
    /// analysis explains (ranked battles of the four rules with all eight players), the player's
    /// own range of X power, the first and the last battle (unix seconds).
    pub fn summary_json(&self) -> String {
        let band = insights::player_band(&self.table);
        serde_json::json!({
            "battles": self.my.len(),
            "ranked": self.table.battles.len(),
            "band": [band.0, band.1],
            "first": self.my.first().map(|b| b.start),
            "last": self.my.last().map(|b| b.start),
        })
        .to_string()
    }

    /// The file (next to the index `global.json`) of the band nearest to the player's own range,
    /// or "" when the index lists none.
    pub fn pick_band(&self, index_json: &str) -> String {
        let Ok(index) = serde_json::from_str::<GlobalIndex>(index_json) else { return String::new() };
        index.pick(insights::player_band(&self.table)).map(|e| e.file.clone()).unwrap_or_default()
    }

    /// The analysis of the player's battles against a band (the band file's bytes), as the JSON
    /// the analysis page shows. `tz_minutes`: the reader's time zone, minutes east of UTC (the win
    /// rate by time of day is by the reader's clock).
    pub fn explain(&self, band: &[u8], tz_minutes: i32) -> Result<String, JsError> {
        let model: BandModel = serde_json::from_slice(band).map_err(|e| JsError::new(&format!("band: {e}")))?;
        Ok(insights::explain(&model, &self.table, &self.my, tz_minutes).to_string())
    }
}
