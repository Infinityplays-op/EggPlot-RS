use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AppConfig {
    pub last_port: String,
    pub pen_up_pos: u16,
    pub pen_down_pos: u16,
    pub pen_delay_ms: u16,
    pub jog_step_size: i32,
    pub draw_speed: f64,
    pub travel_speed: f64,
    pub show_travel_moves: bool,
    pub fit_to_egg: bool,
    pub sphere_mode: bool,
    pub mirror_x: bool,
    pub mirror_y: bool,
    pub enable_hatch: bool,
    pub hatch_spacing: f64,
    pub optimize_paths: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            last_port: String::new(),
            pen_up_pos: 19000,
            pen_down_pos: 13500,
            pen_delay_ms: 150,
            jog_step_size: 100,
            draw_speed: 350.0,
            travel_speed: 900.0,
            show_travel_moves: true,
            fit_to_egg: true,
            enable_hatch: true,
            hatch_spacing: 3.0,
            optimize_paths: true,
            sphere_mode: false,
            mirror_x: true,
            mirror_y: false,
        }
    }
}

impl AppConfig {
    fn config_path() -> PathBuf {
        PathBuf::from("eggplot_config.json")
    }

    pub fn load() -> Self {
        fs::read_to_string(Self::config_path())
            .ok()
            .and_then(|data| serde_json::from_str(&data).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(Self::config_path(), json).map_err(|e| e.to_string())
    }
}
