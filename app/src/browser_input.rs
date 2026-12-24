//! Publishes canvas samples to the shared gameplay input owners.
use crate::semantic_controls;
use bevy::prelude::*;

/// In-memory settings used by gameplay until a menu host replaces them.
#[derive(Resource, Default)]
pub(crate) struct BrowserOptions(
    pub(crate) std::sync::Arc<launcher::menu::settings_options::SettingsOptions>,
);

/// Canvas observations owned by the DOM edge, sampled once per game update.
pub(crate) struct InputSource(pub Box<dyn FnMut() -> semantic_input::DeviceFrame>);

/// Whether the canvas owns the device sample used by this gameplay frame.
#[derive(Resource, Default)]
pub(crate) struct CanvasCapture(bool);

/// Publishes UI ownership and canvas capture for every gameplay input consumer.
pub(crate) fn screen_focus(
    capture: Res<CanvasCapture>,
    player: Res<client_state::PlayerRuntime>,
    ui: Res<client_shell::ui_resources::UiRuntimeResource>,
    presentation: Res<client_shell::ui_resources::UiPresentationResource>,
    world: Res<session_world::ClientWorld>,
    mut focus: ResMut<client_state::ScreenFocus>,
) {
    let focused =
        ui.ui_focused(&player) || presentation.loading_stage().is_some() || world.session.is_none();
    focus.set_if_neq(client_state::ScreenFocus {
        ui_focused: focused,
        absorbs_input: focused || !capture.0,
        steals_mouse: Some(focused),
        ..Default::default()
    });
}

/// Samples the browser canvas without also collecting the native physical input source.
pub(crate) fn sample_input(
    mut source: NonSendMut<InputSource>,
    mut capture: ResMut<CanvasCapture>,
    mut pending: ResMut<semantic_controls::PendingDeviceFrame>,
    world: Res<session_world::ClientWorld>,
    options: Res<BrowserOptions>,
    mut controls: ResMut<client_state::GameplayScreenControls>,
    mut presentation: ResMut<client_shell::ui_resources::UiPresentationResource>,
) {
    let mut frame = (source.0)();
    frame.window_focus_lost |= world.session.is_none();
    capture.0 = !frame.window_focus_lost;
    // While the touch editor is capturing a mapping, physical presses belong to the
    // editor and must not leak through to gameplay or UI shortcuts.
    let mut captured_keys = Vec::new();
    let mut captured_mouse = Vec::new();
    let mut capture_active = false;
    client_shell::ui_resources::update(&mut presentation, |presentation| {
        capture_active = presentation.touch_mapping_capture_active();
        let mut changed = false;
        if capture_active {
            if let Some(keyboard) = frame.keyboard_mouse.as_mut() {
                captured_keys.extend(keyboard.key_edges.pressed.iter().copied());
                captured_mouse.extend(keyboard.mouse_edges.pressed.iter().copied());
                for key in &captured_keys {
                    changed |= presentation.capture_touch_mapping_key(*key);
                }
                for button in &captured_mouse {
                    changed |= presentation.capture_touch_mapping_mouse(*button);
                }
                // Capture owns the entire physical frame, including held keys, modifiers,
                // mouse motion and release edges, until the user exits capture mode.
                keyboard.keys.clear();
                keyboard.mouse_buttons.clear();
                keyboard.key_edges = Default::default();
                keyboard.mouse_edges = Default::default();
                keyboard.mouse_motion = [0.0; 2];
                keyboard.modifiers = Default::default();
            }
        }
        changed
    });
    if capture_active {
        frame.desktop_events = None;
    }
    let pressed = |control| match control {
        semantic_input::PhysicalControl::KeyboardUsage(key) => frame
            .keyboard_mouse
            .as_ref()
            .is_some_and(|keyboard| keyboard.key_edges.pressed.contains(&key)),
        semantic_input::PhysicalControl::MouseButton(button) => frame
            .keyboard_mouse
            .as_ref()
            .is_some_and(|keyboard| keyboard.mouse_edges.pressed.contains(&button)),
        _ => false,
    };
    let binding = launcher::menu::settings_options::BindingId::PickItem;
    controls.pick_block_pressed = !frame.window_focus_lost
        && [
            options.0.named_key_control(binding),
            options.0.secondary_key_control(binding),
        ]
        .into_iter()
        .flatten()
        .any(pressed);
    controls.pick_block_with_data = !frame.window_focus_lost
        && frame
            .keyboard_mouse
            .as_ref()
            .is_some_and(|keyboard| keyboard.modifiers.control);
    controls.hide_hud = options
        .0
        .value(launcher::menu::settings_options::SettingId::HideHud)
        != 0;
    pending.replace(frame);
}

#[cfg(test)]
mod tests;
