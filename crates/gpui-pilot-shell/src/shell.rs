//! Native Shell host configuration for window roles, shell regions, and allowlists.

use gpui_pilot::protocol::{RegionBounds, ShellRegion, WindowRole};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Configuration describing a Native Shell host's windows, excluded non-GPUI regions,
/// and detector thresholds/allowlists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellHostConfig {
    #[serde(default)]
    pub window_roles: HashMap<u64, WindowRole>,
    #[serde(default)]
    pub shell_regions: Vec<ShellRegion>,
    #[serde(default)]
    pub dead_click_allowlist: HashSet<String>,
    #[serde(default)]
    pub occlusion_allowlist: HashSet<String>,
    #[serde(default)]
    pub non_modal_overlay_ids: HashSet<String>,
    #[serde(default = "default_consecutive_frames_threshold")]
    pub consecutive_frames_threshold: usize,
    #[serde(default = "default_ring_capacity")]
    pub ring_capacity: usize,
}

const fn default_consecutive_frames_threshold() -> usize {
    2
}

const fn default_ring_capacity() -> usize {
    32
}

impl Default for ShellHostConfig {
    fn default() -> Self {
        Self {
            window_roles: HashMap::new(),
            shell_regions: Vec::new(),
            dead_click_allowlist: HashSet::new(),
            occlusion_allowlist: HashSet::new(),
            non_modal_overlay_ids: HashSet::new(),
            consecutive_frames_threshold: default_consecutive_frames_threshold(),
            ring_capacity: default_ring_capacity(),
        }
    }
}

impl ShellHostConfig {
    /// Returns true if `bounds` intersects any configured non-GPUI shell region.
    pub fn is_in_shell_region(&self, bounds: &RegionBounds) -> bool {
        self.shell_regions
            .iter()
            .any(|region| region.bounds.intersects(bounds))
    }

    /// Returns true if `(x, y)` falls within any configured non-GPUI shell region.
    pub fn point_in_shell_region(&self, x: f64, y: f64) -> bool {
        self.shell_regions
            .iter()
            .any(|region| region.bounds.contains_point(x, y))
    }

    /// Returns the declared [`WindowRole`] for `window_id`, if registered.
    pub fn window_role(&self, window_id: u64) -> Option<WindowRole> {
        self.window_roles.get(&window_id).copied()
    }
}
