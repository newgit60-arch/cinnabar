//! Saved touch-control placements: positions as fractions of available safe-screen travel, plus
//! optional uniform size multipliers.
use super::SettingsOptions;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ui::mod_touch::TOUCH_CONTROL_SCALE;

/// Fixed-point resolution of persisted normalized positions.
const UNITS: f32 = 10_000.;
/// Fixed-point resolution of persisted scales.
const SCALE_UNITS: f32 = 1_000.;
/// Mod button placements kept for mods that are not loaded, beyond which later names drop.
const MAX_MOD_PLACEMENTS: usize = 64;

/// Only explicit placements and bindings are stored; omitted entries retain authored defaults.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TouchLayout {
    placements: BTreeMap<String, Placement>,
    bindings: BTreeMap<String, TouchBinding>,
    custom_buttons: Vec<CustomTouchButton>,
    /// Named visibility/switching profiles. The first layer is always the default layer.
    layers: Vec<TouchLayer>,
    /// Index of the layer selected when the layout is loaded.
    active_layer: usize,
    swipe_bindings: BTreeMap<String, Vec<TouchSwipeBinding>>,
}

/// A user-created virtual button. Its slot determines a stable gameplay hit id.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CustomTouchButton {
    pub label: String,
}

/// A virtual button may emit several ordinary keyboard and mouse controls.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TouchBinding {
    pub keys: Vec<u16>,
    pub mouse_buttons: Vec<u8>,
    /// Keep the mapped inputs active after a tap; the next tap releases them.
    #[serde(default)]
    pub toggle: bool,
}

/// A named visibility profile. An empty visible-controls list means all controls.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TouchLayer {
    pub name: String,
    pub visible_controls: Vec<String>,
    /// Whether the visible list is explicit; false means all controls are visible.
    pub visibility_configured: bool,
    /// Control name whose tap activates this layer's switch target.
    pub switch_control: Option<String>,
    /// Optional layer activated when this layer's switch control is tapped.
    pub switch_to: Option<usize>,
}

/// Directional gesture associated with a control. The mapped inputs are emitted as a tap.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchSwipeDirection { #[default] Up, Down, Left, Right }

/// A swipe emits ordinary HID keyboard/mouse inputs through the virtual touch path.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TouchSwipeBinding {
    pub direction: TouchSwipeDirection,
    pub binding: TouchBinding,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionedLayout {
    #[serde(default)]
    placements: BTreeMap<String, Placement>,
    #[serde(default)]
    bindings: BTreeMap<String, TouchBinding>,
    #[serde(default)]
    custom_buttons: Vec<CustomTouchButton>,
    #[serde(default)]
    layers: Vec<TouchLayer>,
    #[serde(default)]
    active_layer: usize,
    #[serde(default)]
    swipe_bindings: BTreeMap<String, Vec<TouchSwipeBinding>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredLayout {
    Versioned(VersionedLayout),
    Legacy(BTreeMap<String, Placement>),
}

impl Serialize for TouchLayout {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        struct Stored<'a> {
            placements: &'a BTreeMap<String, Placement>,
            bindings: &'a BTreeMap<String, TouchBinding>,
            custom_buttons: &'a [CustomTouchButton],
            layers: &'a [TouchLayer],
            active_layer: usize,
            swipe_bindings: &'a BTreeMap<String, Vec<TouchSwipeBinding>>,
        }
        Stored {
            placements: &self.placements,
            bindings: &self.bindings,
            custom_buttons: &self.custom_buttons,
            layers: &self.layers,
            active_layer: self.active_layer,
            swipe_bindings: &self.swipe_bindings,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TouchLayout {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Ok(match StoredLayout::deserialize(deserializer)? {
            StoredLayout::Versioned(stored) => Self {
                placements: stored.placements,
                bindings: stored.bindings,
                custom_buttons: stored.custom_buttons,
                layers: stored.layers,
                active_layer: stored.active_layer,
                swipe_bindings: stored.swipe_bindings,
            },
            StoredLayout::Legacy(placements) => Self {
                placements,
                bindings: BTreeMap::new(),
                custom_buttons: Vec::new(),
                layers: Vec::new(),
                active_layer: 0,
                swipe_bindings: BTreeMap::new(),
            },
        })
    }
}

/// One control's fixed-point position and, when resized, its fixed-point scale.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
struct Placement {
    position: [u16; 2],
    scale: Option<u16>,
}

/// Persisted form: `[x, y]` keeps the authored size and `[x, y, scale]` resizes the control.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Stored {
    Scaled([u16; 3]),
    Placed([u16; 2]),
}

impl From<Stored> for Placement {
    fn from(stored: Stored) -> Self {
        match stored {
            Stored::Scaled([x, y, scale]) => Self {
                position: [x, y],
                scale: Some(scale),
            },
            Stored::Placed(position) => Self {
                position,
                scale: None,
            },
        }
    }
}

impl From<Placement> for Stored {
    fn from(placement: Placement) -> Self {
        let [x, y] = placement.position;
        match placement.scale {
            Some(scale) => Self::Scaled([x, y, scale]),
            None => Self::Placed([x, y]),
        }
    }
}

/// Whether a fixed-point scale lies within the player-selectable touch control range.
fn valid_scale(scale: u16) -> bool {
    let [lo, hi] = TOUCH_CONTROL_SCALE.map(|bound| (bound * SCALE_UNITS).round() as u16);
    (lo..=hi).contains(&scale)
}

impl TouchLayout {
    /// Reads a validated position as a fraction of travel after subtracting control size.
    pub fn position(&self, name: &str) -> Option<[f32; 2]> {
        self.placements
            .get(name)
            .map(|placement| placement.position.map(|v| f32::from(v) / UNITS))
    }
    /// The control's uniform size multiplier; unplaced and unresized controls keep `1`.
    pub fn scale(&self, name: &str) -> f32 {
        self.placements
            .get(name)
            .and_then(|placement| placement.scale)
            .map_or(1., |scale| f32::from(scale) / SCALE_UNITS)
    }
    /// Stores a finite, bounded position at the authored size.
    pub fn set(&mut self, name: &str, position: [f32; 2]) {
        self.set_scaled(name, position, 1.);
    }
    /// Stores a finite, bounded position and a scale within [`TOUCH_CONTROL_SCALE`]; the
    /// scale's travel fraction subtracts the scaled control size. Control identities are
    /// checked when loading settings.
    pub fn set_scaled(&mut self, name: &str, position: [f32; 2], scale: f32) {
        let scale = (scale * SCALE_UNITS).round();
        let scale = (scale != SCALE_UNITS).then_some(scale as u16);
        if position
            .into_iter()
            .all(|v| v.is_finite() && (0.0..=1.0).contains(&v))
            && scale.is_none_or(valid_scale)
        {
            self.placements.insert(
                name.to_owned(),
                Placement {
                    position: position.map(|v| (v * UNITS).round() as u16),
                    scale,
                },
            );
        }
    }
    /// The explicitly configured virtual input for a named on-screen control.
    pub fn binding(&self, name: &str) -> Option<&TouchBinding> {
        self.bindings.get(name)
    }

    /// Replaces a control's virtual keyboard/mouse mapping; empty mappings clear the override.
    pub fn set_binding(&mut self, name: &str, mut binding: TouchBinding) {
        binding.keys.sort_unstable();
        binding.keys.dedup();
        binding.mouse_buttons.sort_unstable();
        binding.mouse_buttons.dedup();
        if binding.keys.iter().all(|key| (0x04..=0xe7).contains(key))
            && binding.mouse_buttons.iter().all(|button| (1..=8).contains(button))
            && binding.keys.len() <= 8
            && binding.mouse_buttons.len() <= 8
        {
            if binding.keys.is_empty() && binding.mouse_buttons.is_empty() {
                self.bindings.remove(name);
            } else {
                self.bindings.insert(name.to_owned(), binding);
            }
        }
    }

    /// Returns the configured layers. An empty list behaves as one implicit default layer.
    pub fn layers(&self) -> &[TouchLayer] { &self.layers }

    /// Selects a valid layer index; invalid indices leave the current selection unchanged.
    pub fn set_active_layer(&mut self, index: usize) -> bool {
        if index >= self.layers.len() { return false; }
        self.active_layer = index;
        true
    }

    pub fn active_layer(&self) -> usize { self.active_layer }

    /// Adds a named layer and selects it, preserving the current layer's visibility profile.
    pub fn add_layer(&mut self, name: impl Into<String>) -> Option<usize> {
        if self.layers.len() >= 16 { return None; }
        let name = name.into().trim().to_owned();
        if name.is_empty() || name.chars().count() > 24
            || self.layers.iter().any(|layer| layer.name == name) { return None; }
        self.layers.push(TouchLayer { name, ..Default::default() });
        self.active_layer = self.layers.len() - 1;
        Some(self.active_layer)
    }

    /// Removes the selected layer; a sole remaining layer is retained.
    pub fn remove_active_layer(&mut self) -> bool {
        if self.layers.len() <= 1 || self.active_layer >= self.layers.len() { return false; }
        let removed = self.active_layer;
        self.layers.remove(removed);
        self.active_layer = removed.min(self.layers.len() - 1);
        for layer in &mut self.layers {
            if let Some(target) = layer.switch_to {
                layer.switch_to = if target == removed { None }
                    else if target > removed { Some(target - 1) } else { Some(target) };
            }
        }
        true
    }

    /// Assigns a control on the selected layer to switch to another valid layer.
    pub fn set_active_layer_switch(&mut self, control: Option<String>, target: Option<usize>) -> bool {
        let count = self.layers.len();
        let active = self.active_layer;
        if control.as_ref().is_some_and(|name| name.is_empty() || name.len() > 64)
            || target.is_some_and(|index| index >= count || index == active)
        { return false; }
        let Some(layer) = self.layers.get_mut(active) else { return false };
        layer.switch_control = control;
        layer.switch_to = target;
        true
    }

    /// Sets the selected layer's explicit visibility list, including an empty (hide all) list.
    pub fn set_active_layer_visibility(&mut self, mut visible: Vec<String>) {
        if self.layers.is_empty() {
            self.layers.push(TouchLayer { name: "Default".into(), ..Default::default() });
            self.active_layer = 0;
        }
        visible.sort();
        visible.dedup();
        let layer = &mut self.layers[self.active_layer];
        layer.visible_controls = visible;
        layer.visibility_configured = true;
    }

    /// Replaces layers after validating names, visibility ids and switch destinations.
    pub fn set_layers(&mut self, mut layers: Vec<TouchLayer>) -> bool {
        if layers.len() > 16 { return false; }
        let layer_count = layers.len();
        for layer in &mut layers {
            layer.name = layer.name.trim().to_owned();
            layer.visible_controls.sort();
            layer.visible_controls.dedup();
            layer.visibility_configured |= !layer.visible_controls.is_empty();
            if layer.name.is_empty() || layer.name.chars().count() > 24
                || layer.visible_controls.len() > 64
                || layer.visible_controls.iter().any(|name| name.is_empty() || name.len() > 64)
                || layer.switch_control.as_ref().is_some_and(|name| name.is_empty() || name.len() > 64)
                || layer.switch_to.is_some_and(|target| target >= layer_count)
            { return false; }
        }
        if layers.iter().enumerate().any(|(i, layer)| layers[..i].iter().any(|other| other.name == layer.name)) { return false; }
        self.layers = layers;
        self.active_layer = self.active_layer.min(self.layers.len().saturating_sub(1));
        true
    }

    /// Configures one control's directional swipe bindings.
    pub fn set_swipe_bindings(&mut self, name: &str, mut bindings: Vec<TouchSwipeBinding>) -> bool {
        if name.is_empty() || name.len() > 64 || bindings.len() > 4 { return false; }
        bindings.sort_by_key(|entry| entry.direction);
        for entry in &mut bindings {
            entry.binding.keys.sort_unstable();
            entry.binding.keys.dedup();
            entry.binding.mouse_buttons.sort_unstable();
            entry.binding.mouse_buttons.dedup();
        }
        if bindings.windows(2).any(|pair| pair[0].direction == pair[1].direction) { return false; }
        if bindings.iter().any(|entry| entry.binding.toggle
            || entry.binding.keys.len() > 8
            || entry.binding.mouse_buttons.len() > 8
            || entry.binding.keys.iter().any(|key| !(0x04..=0xe7).contains(key))
            || entry.binding.mouse_buttons.iter().any(|button| !(1..=8).contains(button))
            || (entry.binding.keys.is_empty() && entry.binding.mouse_buttons.is_empty()))
        { return false; }
        if bindings.is_empty() { self.swipe_bindings.remove(name); }
        else { self.swipe_bindings.insert(name.to_owned(), bindings); }
        true
    }

    pub fn swipe_bindings(&self, name: &str) -> &[TouchSwipeBinding] {
        self.swipe_bindings.get(name).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Adds a captured keyboard usage to a control mapping, deduplicating and bounding it.
    pub fn capture_key(&mut self, name: &str, key: u16) -> bool {
        if !(0x04..=0xe7).contains(&key) { return false; }
        let mut binding = self.binding(name).cloned().unwrap_or_default();
        if !binding.keys.contains(&key) && binding.keys.len() >= 8 { return false; }
        binding.keys.push(key);
        self.set_binding(name, binding);
        true
    }

    /// Adds a captured mouse button to a control mapping.
    pub fn capture_mouse_button(&mut self, name: &str, button: u8) -> bool {
        if !(1..=8).contains(&button) { return false; }
        let mut binding = self.binding(name).cloned().unwrap_or_default();
        if !binding.mouse_buttons.contains(&button) && binding.mouse_buttons.len() >= 8 { return false; }
        binding.mouse_buttons.push(button);
        self.set_binding(name, binding);
        true
    }

    /// User-created buttons in stable slot order (maximum 22).
    pub fn custom_buttons(&self) -> &[CustomTouchButton] {
        &self.custom_buttons
    }

    /// Adds a custom button and returns its stable slot. Empty labels and excess controls are
    /// rejected; slot identities remain stable until an explicit removal.
    pub fn add_custom_button(&mut self, label: impl Into<String>) -> Option<usize> {
        if self.custom_buttons.len() >= 22 {
            return None;
        }
        let label = label.into();
        let label = label.trim();
        if label.is_empty() || label.chars().count() > 24 {
            return None;
        }
        let slot = self.custom_buttons.len();
        self.custom_buttons.push(CustomTouchButton { label: label.into() });
        Some(slot)
    }

    /// Renames a user-created button without changing its stable hit id or mapping.
    pub fn rename_custom_button(&mut self, slot: usize, label: impl Into<String>) -> bool {
        let label = label.into();
        let label = label.trim();
        if label.is_empty() || label.chars().count() > 24 {
            return false;
        }
        let Some(button) = self.custom_buttons.get_mut(slot) else {
            return false;
        };
        button.label = label.to_owned();
        true
    }

    /// Removes a custom button and compacts the remaining slots and their saved mappings.
    pub fn remove_custom_button(&mut self, slot: usize) -> bool {
        if slot >= self.custom_buttons.len() {
            return false;
        }
        self.custom_buttons.remove(slot);
        let old_prefix = format!("custom_");
        let mut remapped = BTreeMap::new();
        for (name, binding) in std::mem::take(&mut self.bindings) {
            if let Some(index) = name.strip_prefix(&old_prefix).and_then(|v| v.parse::<usize>().ok()) {
                if index < slot { remapped.insert(name, binding); }
                else if index > slot { remapped.insert(format!("custom_{}", index - 1), binding); }
            } else { remapped.insert(name, binding); }
        }
        self.bindings = remapped;
        let mut remapped_swipes = BTreeMap::new();
        for (name, bindings) in std::mem::take(&mut self.swipe_bindings) {
            if let Some(index) = name.strip_prefix(&old_prefix).and_then(|value| value.parse::<usize>().ok()) {
                if index < slot { remapped_swipes.insert(name, bindings); }
                else if index > slot { remapped_swipes.insert(format!("custom_{}", index - 1), bindings); }
            } else { remapped_swipes.insert(name, bindings); }
        }
        self.swipe_bindings = remapped_swipes;
        for layer in &mut self.layers {
            let mut visible = Vec::new();
            for name in std::mem::take(&mut layer.visible_controls) {
                if let Some(index) = name.strip_prefix(&old_prefix).and_then(|value| value.parse::<usize>().ok()) {
                    if index < slot { visible.push(name); }
                    else if index > slot { visible.push(format!("custom_{}", index - 1)); }
                } else { visible.push(name); }
            }
            layer.visible_controls = visible;
            if let Some(name) = layer.switch_control.take() {
                layer.switch_control = if let Some(index) = name.strip_prefix(&old_prefix).and_then(|value| value.parse::<usize>().ok()) {
                    if index < slot { Some(name) }
                    else if index > slot { Some(format!("custom_{}", index - 1)) }
                    else { None }
                } else { Some(name) };
                if layer.switch_control.is_none() { layer.switch_to = None; }
            }
        }
        let mut placements = BTreeMap::new();
        for (name, placement) in std::mem::take(&mut self.placements) {
            if let Some(index) = name.strip_prefix(&old_prefix).and_then(|v| v.parse::<usize>().ok()) {
                if index < slot { placements.insert(name, placement); }
                else if index > slot { placements.insert(format!("custom_{}", index - 1), placement); }
            } else { placements.insert(name, placement); }
        }
        self.placements = placements;
        true
    }

    /// Iterates explicit virtual input mappings in stable control-name order.
    pub fn bindings(&self) -> impl Iterator<Item = (&str, &TouchBinding)> {
        self.bindings
            .iter()
            .map(|(name, binding)| (name.as_str(), binding))
    }

    /// Keeps only the placements whose names satisfy `keep`.
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.placements.retain(|name, _| keep(name));
    }
    /// Removes obsolete control identities and malformed fixed-point coordinates, and resets
    /// out-of-range scales to the authored size. Mod button placements are kept by name,
    /// bounded, whether or not their mod is loaded.
    pub(super) fn validate(&mut self) {
        if let Some(position) = self.placements.remove("emote") {
            self.placements.entry("utilities".into()).or_insert(position);
        }
        let document: serde_json::Value =
            serde_json::from_slice(assets::TOUCH_LAYOUT).expect("built-in touch layout parses");
        let mut names = std::collections::BTreeSet::new();
        control_names(&document, &mut names);
        let mut mods = 0;
        self.placements.retain(|name, placement| {
            let custom = name.strip_prefix("custom_")
                .and_then(|slot| slot.parse::<usize>().ok())
                .is_some_and(|slot| slot < self.custom_buttons.len());
            let known = if ui::mod_touch::is_placement_name(name) {
                mods += 1;
                mods <= MAX_MOD_PLACEMENTS
            } else {
                name != "look" && (names.contains(name.as_str()) || custom)
            };
            placement.scale = placement
                .scale
                .filter(|&scale| valid_scale(scale) && f32::from(scale) != SCALE_UNITS);
            known && placement.position.iter().all(|v| f32::from(*v) <= UNITS)
        });
        self.custom_buttons.truncate(22);
        self.layers.truncate(16);
        if self.layers.iter().enumerate().any(|(i, layer)| layer.name.is_empty() || layer.name.chars().count() > 24 || layer.switch_control.as_ref().is_some_and(|name| name.is_empty() || name.len() > 64) || layer.switch_to.is_some_and(|target| target >= self.layers.len()) || self.layers[..i].iter().any(|other| other.name == layer.name)) {
            self.layers.clear();
        }
        self.active_layer = self.active_layer.min(self.layers.len().saturating_sub(1));
        for layer in &mut self.layers {
            layer.name = layer.name.trim().to_owned();
            layer.visible_controls.sort();
            layer.visible_controls.dedup();
            layer.visible_controls.truncate(64);
            layer.visibility_configured |= !layer.visible_controls.is_empty();
        }
        let custom_count = self.custom_buttons.len();
        let valid_control_name = |name: &str| {
            names.contains(name)
                || name.strip_prefix("custom_").and_then(|slot| slot.parse::<usize>().ok())
                    .is_some_and(|slot| slot < custom_count)
                || name.strip_prefix("mod_").and_then(|slot| slot.parse::<usize>().ok())
                    .is_some_and(|slot| slot < ui::mod_touch::MAX_PRESENTED_TOUCH_BUTTONS)
        };
        let layer_count = self.layers.len();
        for layer in &mut self.layers {
            layer.visible_controls.retain(|name| valid_control_name(name));
            if layer.switch_control.as_deref().is_some_and(|name| !valid_control_name(name))
                || layer.switch_to.is_some_and(|target| target >= layer_count)
            {
                layer.switch_control = None;
                layer.switch_to = None;
            }
        }
        self.swipe_bindings.retain(|name, entries| valid_control_name(name) && entries.len() <= 4 && {
            entries.sort_by_key(|entry| entry.direction);
            for entry in entries.iter_mut() {
                entry.binding.keys.sort_unstable();
                entry.binding.keys.dedup();
                entry.binding.mouse_buttons.sort_unstable();
                entry.binding.mouse_buttons.dedup();
            }
            !entries.windows(2).any(|pair| pair[0].direction == pair[1].direction)
                && entries.iter().all(|entry| !entry.binding.toggle && entry.binding.keys.len() <= 8 && entry.binding.mouse_buttons.len() <= 8
                    && entry.binding.keys.iter().all(|key| (0x04..=0xe7).contains(key))
                    && entry.binding.mouse_buttons.iter().all(|button| (1..=8).contains(button))
                    && (!entry.binding.keys.is_empty() || !entry.binding.mouse_buttons.is_empty()))
        });
        self.bindings.retain(|name, binding| {
            valid_control_name(name) && binding.keys.len() <= 8
                && binding.mouse_buttons.len() <= 8
                && binding.keys.iter().all(|key| (0x04..=0xe7).contains(key))
                && binding.mouse_buttons.iter().all(|button| (1..=8).contains(button))
                && (!binding.keys.is_empty() || !binding.mouse_buttons.is_empty())
        });
    }
}
/// Derives identities from the authored control actions rather than maintaining a second registry.
fn control_names<'a>(
    value: &'a serde_json::Value,
    names: &mut std::collections::BTreeSet<&'a str>,
) {
    match value {
        serde_json::Value::String(text) => {
            if let Some(name) = text
                .strip_prefix("cinnabar.touch.")
                .filter(|name| !name.is_empty())
            {
                names.insert(name);
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                control_names(value, names);
            }
        }
        serde_json::Value::Object(values) => {
            for value in values.values() {
                control_names(value, names);
            }
        }
        _ => {}
    }
}

impl SettingsOptions {
    /// The saved layout used by both touch rendering and input regions.
    pub fn touch_layout(&self) -> &TouchLayout {
        &self.touch_layout
    }
    /// Replaces a completed layout draft; callers persist only after Save.
    pub fn set_touch_layout(&mut self, mut layout: TouchLayout) {
        layout.validate();
        self.touch_layout = layout;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn emote_button_placement_migrates_to_the_utility_trigger() {
        let options =
            SettingsOptions::decode(br#"{"touch_layout":{"emote":[1234,7500]}}"#).unwrap();
        assert_eq!(
            options.touch_layout().position("utilities"),
            Some([0.1234, 0.75])
        );
        assert_eq!(options.touch_layout().position("emote"), None);
        let both = SettingsOptions::decode(
            br#"{"touch_layout":{"emote":[1234,7500],"utilities":[2500,5000]}}"#,
        )
        .unwrap();
        assert_eq!(both.touch_layout().position("utilities"), Some([0.25, 0.5]));
    }

    #[test]
    fn positions_round_trip_and_reject_stale_or_invalid_controls() {
        let mut options = SettingsOptions::default();
        let mut layout = TouchLayout::default();
        layout.set("jump", [0.1234, 0.75]);
        layout.set("look", [0.5, 0.5]);
        layout.set("old-control", [0.5, 0.5]);
        layout.set("chat", [f32::NAN, 0.]);
        options.set_touch_layout(layout);
        let decoded = SettingsOptions::decode(&serde_json::to_vec(&options).unwrap()).unwrap();
        assert_eq!(
            decoded.touch_layout().position("jump"),
            Some([0.1234, 0.75])
        );
        for name in ["look", "old-control", "chat"] {
            assert_eq!(decoded.touch_layout().position(name), None);
        }
        let old = SettingsOptions::decode(b"{}").unwrap();
        assert_eq!(old.touch_layout(), &TouchLayout::default());
        let corrupt = SettingsOptions::decode(br#"{"touch_layout":{"jump":[65535,4]}}"#).unwrap();
        assert_eq!(corrupt.touch_layout().position("jump"), None);
    }

    /// Resized controls round-trip their scale, while older two-value placements, unit scales
    /// and out-of-range scales keep the authored size.
    #[test]
    fn scales_round_trip_beside_legacy_positions() {
        let mut layout = TouchLayout::default();
        layout.set_scaled("jump", [0.25, 0.5], 1.75);
        layout.set_scaled("sneak", [0.25, 0.5], 1.);
        layout.set_scaled("sprint", [0.25, 0.5], 100.);
        let mut options = SettingsOptions::default();
        options.set_touch_layout(layout);
        let encoded = serde_json::to_value(&options).unwrap();
        assert_eq!(
            encoded["touch_layout"]["placements"]["jump"],
            serde_json::json!([2500, 5000, 1750])
        );
        assert_eq!(
            encoded["touch_layout"]["placements"]["sneak"],
            serde_json::json!([2500, 5000])
        );
        let decoded = SettingsOptions::decode(&serde_json::to_vec(&options).unwrap()).unwrap();
        let layout = decoded.touch_layout();
        assert_eq!(layout.position("jump"), Some([0.25, 0.5]));
        assert_eq!(layout.scale("jump"), 1.75);
        assert_eq!(layout.scale("sneak"), 1.);
        assert_eq!(layout.position("sprint"), None);
        let stored = SettingsOptions::decode(
            br#"{"touch_layout":{"jump":[2500,5000],"chat":[1,2,9000],"menu":[1,2,1000]}}"#,
        )
        .unwrap();
        let layout = stored.touch_layout();
        assert_eq!(layout.scale("jump"), 1.);
        assert_eq!(layout.position("chat"), Some([0.0001, 0.0002]));
        assert_eq!(layout.scale("chat"), 1.);
        assert_eq!(layout.scale("menu"), 1.);
        assert_eq!(
            serde_json::to_value(layout).unwrap()["placements"]["menu"],
            serde_json::json!([1, 2])
        );
    }

    /// Mod button placements persist by id while their mod is unloaded, within a bound.
    #[test]
    fn mod_button_placements_persist_by_name_and_are_bounded() {
        let mut layout = TouchLayout::default();
        layout.set("mod-client-menu", [0.25, 0.5]);
        layout.set("mod-Bad", [0.25, 0.5]);
        for index in 0..MAX_MOD_PLACEMENTS {
            layout.set(&format!("mod-x{index:03}"), [0.5, 0.5]);
        }
        let mut options = SettingsOptions::default();
        options.set_touch_layout(layout);
        let decoded = SettingsOptions::decode(&serde_json::to_vec(&options).unwrap()).unwrap();
        let layout = decoded.touch_layout();
        assert_eq!(layout.position("mod-client-menu"), Some([0.25, 0.5]));
        assert_eq!(layout.position("mod-Bad"), None);
        assert_eq!(layout.position("mod-x000"), Some([0.5, 0.5]));
        assert_eq!(
            layout.position(&format!("mod-x{:03}", MAX_MOD_PLACEMENTS - 1)),
            None
        );
    }

    #[test]
    fn custom_touch_buttons_and_their_bindings_round_trip_and_compact_on_remove() {
        let mut layout = TouchLayout::default();
        assert_eq!(layout.add_custom_button("Attack"), Some(0));
        assert_eq!(layout.add_custom_button("Jump"), Some(1));
        layout.set("custom_1", [0.3, 0.7]);
        layout.set_binding("custom_1", TouchBinding {
            keys: vec![0x04],
            mouse_buttons: vec![1],
            toggle: true,
        });
        let mut options = SettingsOptions::default();
        options.set_touch_layout(layout);
        let decoded = SettingsOptions::decode(&serde_json::to_vec(&options).unwrap()).unwrap();
        let mut restored = decoded.touch_layout().clone();
        assert_eq!(restored.custom_buttons().len(), 2);
        assert_eq!(restored.custom_buttons()[1].label, "Jump");
        assert_eq!(restored.position("custom_1"), Some([0.3, 0.7]));
        assert!(restored.binding("custom_1").unwrap().toggle);
        assert!(restored.remove_custom_button(0));
        assert_eq!(restored.custom_buttons()[0].label, "Jump");
        assert_eq!(restored.position("custom_0"), Some([0.3, 0.7]));
        assert!(restored.binding("custom_0").unwrap().toggle);
    }

    #[test]
    fn touch_layers_swipes_and_capture_helpers_round_trip() {
        let mut layout = TouchLayout::default();
        assert!(layout.capture_key("custom_0", 0x2c));
        assert!(layout.capture_mouse_button("custom_0", 1));
        assert!(layout.set_layers(vec![
            TouchLayer { name: "Combat".into(), visible_controls: vec!["attack".into()], visibility_configured: false, switch_control: Some("custom_0".into()), switch_to: Some(1) },
            TouchLayer { name: "Build".into(), visible_controls: vec!["use".into()], visibility_configured: false, switch_control: Some("custom_0".into()), switch_to: Some(0) },
        ]));
        assert!(layout.set_active_layer(1));
        assert!(layout.set_swipe_bindings("custom_0", vec![
            TouchSwipeBinding { direction: TouchSwipeDirection::Up, binding: TouchBinding { keys: vec![0x2c], ..Default::default() } }
        ]));
        let mut options = SettingsOptions::default();
        options.set_touch_layout(layout);
        let restored = SettingsOptions::decode(&serde_json::to_vec(&options).unwrap()).unwrap();
        let layout = restored.touch_layout();
        assert_eq!(layout.active_layer(), 1);
        assert_eq!(layout.layers().len(), 2);
        assert_eq!(layout.binding("custom_0").unwrap().keys, [0x2c]);
        assert_eq!(layout.swipe_bindings("custom_0")[0].direction, TouchSwipeDirection::Up);
    }

    #[test]
    fn removing_custom_controls_remaps_layer_and_swipe_references() {
        let mut layout = TouchLayout::default();
        layout.add_custom_button("First");
        layout.add_custom_button("Second");
        assert!(layout.set_layers(vec![TouchLayer {
            name: "Layer".into(),
            visible_controls: vec!["custom_1".into()],
            visibility_configured: true,
            switch_control: Some("custom_1".into()),
            switch_to: None,
        }]));
        assert!(layout.set_swipe_bindings("custom_1", vec![TouchSwipeBinding {
            direction: TouchSwipeDirection::Right,
            binding: TouchBinding { keys: vec![0x2c], ..Default::default() },
        }]));
        assert!(layout.remove_custom_button(0));
        assert_eq!(layout.layers()[0].visible_controls, ["custom_0"]);
        assert_eq!(layout.layers()[0].switch_control.as_deref(), Some("custom_0"));
        assert_eq!(layout.swipe_bindings("custom_0").len(), 1);
        assert!(layout.swipe_bindings("custom_1").is_empty());
    }

    #[test]
    fn layers_can_be_added_removed_and_configured_for_visibility_and_switching() {
        let mut layout = TouchLayout::default();
        assert_eq!(layout.add_layer("Combat"), Some(0));
        assert_eq!(layout.add_layer("Build"), Some(1));
        assert!(layout.set_active_layer_visibility(vec!["attack".into()]));
        assert!(layout.set_active_layer_switch(Some("custom_0".into()), Some(0)));
        assert!(layout.remove_active_layer());
        assert_eq!(layout.active_layer(), 0);
        assert_eq!(layout.layers().len(), 1);
        assert!(!layout.remove_active_layer());
        assert_eq!(layout.layers()[0].switch_to, None);
    }

    #[test]
    fn invalid_swipe_codes_and_layer_targets_are_rejected() {
        let mut layout = TouchLayout::default();
        assert!(!layout.capture_key("jump", 0x03));
        assert!(!layout.capture_mouse_button("jump", 9));
        assert!(!layout.set_layers(vec![TouchLayer { name: "Bad".into(), switch_to: Some(2), ..Default::default() }]));
        assert!(!layout.set_swipe_bindings("jump", vec![TouchSwipeBinding {
            direction: TouchSwipeDirection::Left,
            binding: TouchBinding { keys: vec![0x03], ..Default::default() },
        }]));
    }

    #[test]
    fn toggle_binding_round_trips_and_defaults_off_for_legacy_data() {
        let mut layout = TouchLayout::default();
        layout.set_binding(
            "sprint",
            TouchBinding {
                keys: vec![0xe0],
                mouse_buttons: Vec::new(),
                toggle: true,
            },
        );
        let mut options = SettingsOptions::default();
        options.set_touch_layout(layout);
        let restored = SettingsOptions::decode(&serde_json::to_vec(&options).unwrap()).unwrap();
        assert!(restored.touch_layout().binding("sprint").unwrap().toggle);

        let legacy = SettingsOptions::decode(
            br#"{"touch_layout":{"bindings":{"sprint":{"keys":[224],"mouse_buttons":[]}}}}"#,
        )
        .unwrap();
        assert!(!legacy.touch_layout().binding("sprint").unwrap().toggle);
    }

    #[test]
    fn virtual_button_bindings_round_trip_and_validate_hid_codes() {
        let mut layout = TouchLayout::default();
        layout.set_binding(
            "attack",
            TouchBinding {
                keys: vec![0x04, 0x04],
                mouse_buttons: vec![1, 3, 3],
                toggle: false,
            },
        );
        layout.set_binding(
            "use",
            TouchBinding {
                keys: vec![0x03],
                mouse_buttons: Vec::new(),
                toggle: false,
            },
        );
        assert_eq!(
            layout.binding("attack"),
            Some(&TouchBinding {
                keys: vec![0x04],
                mouse_buttons: vec![1, 3],
                toggle: false,
            })
        );
        assert_eq!(layout.binding("use"), None);

        let mut options = SettingsOptions::default();
        options.set_touch_layout(layout);
        let decoded = SettingsOptions::decode(&serde_json::to_vec(&options).unwrap()).unwrap();
        assert_eq!(
            decoded.touch_layout().binding("attack"),
            Some(&TouchBinding {
                keys: vec![0x04],
                mouse_buttons: vec![1, 3],
                toggle: false,
            })
        );

    }

}