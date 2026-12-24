//! The built-in touch draft shares the mod editor's geometry, snapping and input handling.
use super::*;
pub(super) mod factory;
use launcher::menu::{MenuView, settings_options::touch_layout::TouchLayout};
use ui::mod_hud::{Card, Hud};

/// Global binding carrying a placeable control's uniform paint scale; unset keeps `1`.
pub(super) fn scale_binding(name: &str) -> String {
    format!("#touch_{name}_scale")
}

/// Allows host placement deltas and a top-left-anchored paint scale on actual controls while
/// preserving their authored anchors and the layout of their neighbours.
pub(super) fn enable_placement(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            let control = object
                .get("$control")
                .and_then(serde_json::Value::as_str)
                .filter(|name| control_id(Some(name)).is_some_and(placeable_control));
            let movement = object
                .get("button_mappings")
                .and_then(serde_json::Value::as_array)
                .and_then(|items| {
                    items.iter().find_map(|item| {
                        item["to_button_id"].as_str().filter(|id| {
                            matches!(*id, "cinnabar.touch.joystick" | "cinnabar.touch.dpad")
                        })
                    })
                });
            if let Some(name) = control
                .or(movement)
                .and_then(|id| id.strip_prefix("cinnabar.touch."))
            {
                let binding = serde_json::json!({
                    "binding_name": scale_binding(name),
                    "binding_name_override": json_ui::transform::SCALE_BINDING,
                });
                object.insert("draggable".into(), serde_json::json!("both"));
                object.insert(
                    json_ui::transform::TRANSFORM_PROPERTY.into(),
                    serde_json::json!({
                        json_ui::transform::SCALE_FIELD: 1,
                        json_ui::transform::ORIGIN_FIELD: [0, 0],
                    }),
                );
                match object
                    .get_mut("bindings")
                    .and_then(serde_json::Value::as_array_mut)
                {
                    Some(bindings) => bindings.push(binding),
                    None => {
                        object.insert("bindings".into(), serde_json::json!([binding]));
                    }
                }
            }
            for child in object.values_mut() {
                enable_placement(child);
            }
            // Packed items cannot translate themselves. Give movable buttons an unpacked
            // parent so each retains the row's factory geometry and can travel independently.
            if object.get("type").and_then(serde_json::Value::as_str) == Some("stack_panel")
                && let Some(children) = object
                    .get_mut("controls")
                    .and_then(serde_json::Value::as_array_mut)
            {
                for child in children {
                    let movable = child
                        .as_object()
                        .and_then(|named| named.iter().next())
                        .is_some_and(|(_, properties)| properties["draggable"] == "both");
                    if movable {
                        let name = child
                            .as_object()
                            .unwrap()
                            .keys()
                            .next()
                            .unwrap()
                            .split('@')
                            .next()
                            .unwrap()
                            .to_owned();
                        let button = std::mem::take(child);
                        *child = serde_json::json!({format!("{name}_slot"): {
                            "type":"panel", "size":["100%c","100%c"], "controls":[button]
                        }});
                    }
                }
            }
        }
        serde_json::Value::Array(items) => {
            for child in items {
                enable_placement(child);
            }
        }
        _ => {}
    }
}

impl UiPresentationRuntime {
    /// Paints actual touch artwork below the shared editor chrome, replacing only Settings.
    pub(in super::super::super) fn append_touch_editor(
        &mut self,
        runtime: &UiRuntime,
        view: &MenuView,
        nodes: &mut Vec<UiNode>,
        next: &mut u32,
        metrics: TextMetrics,
        content: [f32; 2],
    ) -> Result<(), UiPresentationError> {
        // Measure factory geometry even on a desktop host without gameplay touch controls.
        let px = metrics.scale.get() * FONT_DESIGN_PIXEL_TEXELS as f32;
        if self.screens.touch.editor.is_none()
            || self.screens.touch.editor_viewport != Some((content, px, self.safe_area))
        {
            let enabled = self.screens.touch.enabled;
            self.screens.touch.enabled = true;
            let rollback = (nodes.len(), *next);
            let measured = self.append_touch_controls(runtime, nodes, next, metrics, content);
            nodes.truncate(rollback.0);
            *next = rollback.1;
            self.screens.touch.enabled = enabled;
            measured?;
            let Some(base) = self.screens.touch.base.as_ref() else {
                return Ok(());
            };
            let anchors = factory::anchors();
            let cards: Vec<_> = base
                .hits
                .iter()
                .filter_map(|hit| {
                    let id = control_id(hit.pressed.as_deref())?;
                    if !placeable_control(id) {
                        return None;
                    }
                    let name = hit.pressed.as_deref()?.strip_prefix("cinnabar.touch.")?;
                    let viewport = self.screens.touch.base_viewport.expect("measured viewport");
                    let mods = &self.screens.touch.mod_buttons;
                    let key = mod_buttons::placement_name(mods, name)?;
                    let button = mod_buttons::slot(name).and_then(|slot| mods.get(slot));
                    let anchor = button.map_or_else(
                        || *anchors.get(name).expect("authored touch control anchor"),
                        |button| button.anchor,
                    );
                    // The factory position matches gameplay, which fits the D-pad on screen.
                    let origin = if id == touch::DPAD {
                        utilities::fit_inside(hit, viewport.0, viewport.1)
                    } else {
                        [hit.rect.x, hit.rect.y]
                    };
                    let offset = anchor.offset_for_origin(
                        origin,
                        [hit.rect.w, hit.rect.h],
                        viewport.0.map(|v| f64::from(v / viewport.1)),
                    );
                    let saved = view.settings_options.touch_layout();
                    Some(Card {
                        editor_label: button.map_or_else(
                            || builtin_label(name).into(),
                            |button| button.label.clone(),
                        ),
                        position: saved.position(&key),
                        scale: saved.scale(&key),
                        id: key,
                        anchor,
                        offset,
                        reset_anchor: Some(anchor),
                        reset_offset: Some(offset),
                        reset_scale: Some(1.),
                        background_opacity: 0.,
                        background_radius: 0.,
                        // Fixed host previews keep their measured bounds.
                        editor_size: Some([hit.rect.w as f32, hit.rect.h as f32]),
                        width: 1.,
                        ..Card::default()
                    })
                })
                .collect();
            if let Some(editor) = &mut self.screens.touch.editor {
                editor
                    .reflow_factory(&cards)
                    .expect("measured touch controls retain their identities");
            } else {
                self.screens.touch.editor_original = Some(self.screens.touch.saved.clone());
                self.screens.touch.editor = Some(
                    mod_ui::HudEditor::new(&Hud {
                        cards,
                        resizable: true,
                        scale_range: Some(ui::mod_touch::TOUCH_CONTROL_SCALE),
                        ..Hud::default()
                    })
                    .expect("measured touch controls form a valid layout"),
                );
                self.refresh_touch_editor_layer_visibility();
            }
            self.screens.touch.editor_viewport = Some((content, px, self.safe_area));
        }
        let translate = |key: &str| runtime.translation(key);
        let editor = self.screens.touch.editor.as_mut().expect("opened");
        let rollback = nodes.len();
        editor.paint(
            self.engine.as_deref(),
            &mut PaintFrame {
                layouts: &mut self.text.layouts,
                font: &self.text.font,
                metrics,
                solid_page: self.images.solid_texture_page,
                safe_area: self.safe_area,
                content,
                translate: &translate,
                language: runtime.text_generation(),
                now: self.time.clock.seconds(),
                nodes,
                next,
                renderers: &mut [],
            },
            view.settings_options
                .value(launcher::menu::settings_options::SettingId::ScreenAnimations)
                != 0,
        );
        let chrome = nodes.split_off(rollback);
        self.append_touch_controls(runtime, nodes, next, metrics, content)?;
        nodes.extend(chrome);
        // Editor previews must never become gameplay activation regions.
        self.screens.touch.frame = None;
        Ok(())
    }
    /// Last painted control rectangle in window-logical coordinates for scripted UI captures.
    #[cfg(any(test, feature = "test-support"))]
    pub fn touch_editor_bounds(&self, name: &str) -> Option<[f32; 4]> {
        let (_, (content, px, safe)) = self
            .screens
            .touch
            .base
            .as_ref()
            .zip(self.screens.touch.base_viewport)?;
        let _ = content;
        let (_, rect) = self
            .screens
            .touch
            .editor
            .as_ref()?
            .rectangles()
            .find(|(id, _)| *id == name)?;
        Some([
            safe.left() + rect[0] as f32 * px,
            safe.top() + rect[1] as f32 * px,
            rect[2] as f32 * px,
            rect[3] as f32 * px,
        ])
    }
    fn persist_touch_editor_layer_visibility(&mut self) {
        let Some(editor) = self.screens.touch.editor.as_ref() else { return };
        let hidden = editor.hidden_card_ids();
        let custom_count = editor.draft().cards.iter()
            .filter_map(|card| card.id.strip_prefix("custom_").and_then(|slot| slot.parse::<usize>().ok()))
            .max().map_or(0, |slot| slot + 1);
        let mut controls: Vec<(String, String)> = CONTROLS.iter().chain(UTILITY_ACTIONS)
            .map(|(name, _)| ((*name).to_owned(), (*name).to_owned())).collect();
        controls.extend((0..custom_count).map(|slot| {
            let name = format!("custom_{slot}");
            (name.clone(), name)
        }));
        controls.extend((0..self.screens.touch.mod_buttons.len()).map(|slot| {
            let layout_name = format!("mod_{slot}");
            let card_name = mod_buttons::placement_name(&self.screens.touch.mod_buttons, &layout_name)
                .unwrap_or_else(|| layout_name.clone());
            (layout_name, card_name)
        }));
        let visible = controls.into_iter()
            .filter_map(|(layout_name, card_name)| (!hidden.contains(&card_name)).then_some(layout_name))
            .collect();
        self.screens.touch.saved.set_active_layer_visibility(visible);
    }

    fn refresh_touch_editor_layer_visibility(&mut self) {
        let Some(layer) = self.screens.touch.saved.layers()
            .get(self.screens.touch.saved.active_layer()) else { return };
        let configured = layer.visibility_configured;
        let visible = layer.visible_controls.clone();
        let buttons = self.screens.touch.mod_buttons.clone();
        let Some(editor) = self.screens.touch.editor.as_mut() else { return };
        let hidden = editor.draft().cards.iter().filter_map(|card| {
            let layout_name = buttons.iter().enumerate().find_map(|(slot, _)| {
                let name = format!("mod_{slot}");
                (mod_buttons::placement_name(&buttons, &name).as_deref() == Some(card.id.as_str()))
                    .then_some(name)
            }).unwrap_or_else(|| card.id.clone());
            (configured && !visible.contains(&layout_name)).then_some(card.id.clone())
        }).collect::<Vec<_>>();
        editor.replace_hidden_card_ids(hidden);
    }

    fn touch_editor_selected_control_name(&self) -> Option<String> {
        let selected = self.screens.touch.editor.as_ref()?.selected_card_id()?;
        self.screens.touch.mod_buttons.iter().enumerate().find_map(|(slot, _)| {
            let layout_name = format!("mod_{slot}");
            (mod_buttons::placement_name(&self.screens.touch.mod_buttons, &layout_name).as_deref() == Some(selected))
                .then_some(layout_name)
        }).or_else(|| Some(selected.to_owned()))
    }

    /// Last painted editing action in window-logical coordinates for scripted captures.
    #[cfg(any(test, feature = "test-support"))]
    pub fn touch_editor_action_bounds(&self, action: &str) -> Option<[f32; 4]> {
        self.screens.touch.editor.as_ref()?.action_bounds(action)
    }
    /// Editor card index of a placement name, which its `hud.resize:<index>:<corner>` handles
    /// carry, for scripted captures.
    #[cfg(any(test, feature = "test-support"))]
    pub fn touch_editor_card_index(&self, name: &str) -> Option<usize> {
        let editor = self.screens.touch.editor.as_ref()?;
        editor.draft().cards.iter().position(|card| card.id == name)
    }
    /// Whether the touch layout editor currently owns pointer input.
    pub fn touch_editor_open(&self) -> bool {
        self.screens.touch.editor.is_some()
    }
    /// Current editor action, used to defer toolbar taps until the owning finger releases.
    pub fn touch_editor_action_at(&mut self, at: [f32; 2]) -> Option<String> {
        let action = self.screens.touch.editor.as_ref()?.action_at(at)?.to_owned();
        self.handle_touch_editor_action(&action);
        Some(action)
    }

    fn handle_touch_editor_action(&mut self, action: &str) {
        if matches!(action, "hud.layer_next" | "hud.layer_add" | "hud.layer_delete") {
            self.persist_touch_editor_layer_visibility();
        }
        match action {
            "hud.layer_next" => {
                let count = self.screens.touch.saved.layers().len();
                if count == 0 {
                    self.screens.touch.saved.add_layer("Layer 1");
                } else {
                    let next = (self.screens.touch.saved.active_layer() + 1) % count;
                    self.screens.touch.saved.set_active_layer(next);
                }
            }
            "hud.layer_add" => {
                let mut suffix = self.screens.touch.saved.layers().len() + 1;
                let name = loop {
                    let candidate = format!("Layer {suffix}");
                    if !self.screens.touch.saved.layers().iter().any(|layer| layer.name == candidate) {
                        break candidate;
                    }
                    suffix += 1;
                };
                self.screens.touch.saved.add_layer(name);
            }
            "hud.layer_delete" => { self.screens.touch.saved.remove_active_layer(); }
            "hud.layer_switch" => {
                if let Some(name) = self.touch_editor_selected_control_name() {
                    let active = self.screens.touch.saved.active_layer();
                    let current = self.screens.touch.saved.layers().get(active)
                        .and_then(|layer| layer.switch_control.as_deref());
                    if current == Some(name.as_str()) {
                        self.screens.touch.saved.set_active_layer_switch(None, None);
                    } else {
                        let count = self.screens.touch.saved.layers().len();
                        if count > 1 {
                            let target = (active + 1) % count;
                            self.screens.touch.saved.set_active_layer_switch(Some(name), Some(target));
                        }
                    }
                }
            }
            _ => {}
        }
        if matches!(action, "hud.layer_next" | "hud.layer_add" | "hud.layer_delete") {
            self.refresh_touch_editor_layer_visibility();
        }
        if action == "hud.bind" || action.starts_with("hud.swipe_") {
            let Some(name) = self.touch_editor_selected_control_name() else { return };
            let target = match action {
                "hud.bind" => name,
                "hud.swipe_up" => format!("swipe:{name}:up"),
                "hud.swipe_down" => format!("swipe:{name}:down"),
                "hud.swipe_left" => format!("swipe:{name}:left"),
                "hud.swipe_right" => format!("swipe:{name}:right"),
                _ => return,
            };
            let capture = &mut self.screens.touch.mapping_capture;
            if capture.as_deref() == Some(target.as_str()) {
                *capture = None;
            } else {
                *capture = Some(target);
            }
        }
    }
    /// Routes a single captured pointer in window-logical coordinates.
    pub fn touch_editor_pointer(&mut self, at: [f32; 2], pressed: bool, held: bool) {
        let action = if let Some(editor) = &mut self.screens.touch.editor {
            editor.host_pointer(at, pressed, held);
            editor.take_host_action()
        } else {
            None
        };
        if let Some(action) = action {
            self.handle_touch_editor_action(&action);
        }
    }
    /// Cancels a finger independently from Save/Cancel for the whole draft.
    /// Whether the layout editor was open to cancel its pointer.
    pub fn cancel_touch_editor_pointer(&mut self) -> bool {
        if let Some(editor) = &mut self.screens.touch.editor {
            editor.cancel_pointer();
            return true;
        }
        false
    }
    /// Samples Shift independently of key repetition for continuous snap bypass.
    pub fn touch_editor_modifiers(&mut self, modifiers: ui::mod_panel::FieldModifiers) {
        if let Some(editor) = &mut self.screens.touch.editor {
            editor.set_snap_bypass(modifiers.shift);
        }
    }
    /// Routes editor shortcuts without sending any editing key to gameplay.
    pub fn touch_editor_key(&mut self, key: &str, modifiers: ui::mod_panel::FieldModifiers) {
        if let Some(editor) = &mut self.screens.touch.editor {
            editor.host_key(key, modifiers);
        }
    }
    /// Drops an abandoned settings surface and all retained input geometry.
    /// Whether the editor was open or left anything to install.
    pub fn close_touch_editor(&mut self) -> bool {
        let state = &mut self.screens.touch;
        let mut changed = state.editor.take().is_some() | state.editor_viewport.take().is_some();
        if let Some(original) = state.editor_original.take() {
            state.saved = original;
            state.catalog = None;
            state.base = None;
            state.base_viewport = None;
            changed = true;
        }
        if let Some(buttons) = state.deferred_mod_buttons.take() {
            state.install_mod_buttons(buttons.iter().map(|(owner, button)| (*owner, button)));
            changed = true;
        }
        changed
    }
    /// A completed transaction: Save returns its layout; Cancel returns no replacement.
    pub fn take_touch_editor_result(&mut self) -> Option<Option<TouchLayout>> {
        let custom_buttons: Vec<(usize, String)> = self.screens.touch.editor.as_ref()?
            .draft().cards.iter().filter_map(|card| {
                let slot = card.id.strip_prefix("custom_")?.parse::<usize>().ok()?;
                Some((slot, card.editor_name().to_owned()))
            }).collect();
        let result = self.screens.touch.editor.as_mut()?.take_result()?;
        let hidden_cards = result.hidden_cards.clone();
        if result.saved {
            self.screens.touch.editor_original = None;
        }
        let layout = result.saved.then(|| {
            // The editor owns custom-button creation/deletion; reconcile definitions before
            // applying the same transaction's geometry so ids, mappings and placements agree.
            let mut layout = self.screens.touch.saved.clone();
            let desired = custom_buttons.len();
            while layout.custom_buttons().len() > desired {
                let last = layout.custom_buttons().len() - 1;
                layout.remove_custom_button(last);
            }
            for (slot, label) in custom_buttons {
                while layout.custom_buttons().len() <= slot {
                    let next = layout.custom_buttons().len();
                    let _ = layout.add_custom_button(format!("Button {}", next + 1));
                }
                layout.rename_custom_button(slot, label);
            }
            let custom_count = layout.custom_buttons().len();
            layout.retain(|name| {
                (ui::mod_touch::is_placement_name(name)
                    || name.strip_prefix("custom_").and_then(|slot| slot.parse::<usize>().ok())
                        .is_some_and(|slot| slot < custom_count))
                    && !result
                        .placements
                        .iter()
                        .any(|placement| placement.id == name)
            });
            // Convert the editor's per-card visibility toggles into the selected layer's
            // explicit visible set. Controls absent from the current mode remain visible.
            let mut all_controls: Vec<(String, String)> = CONTROLS.iter().chain(UTILITY_ACTIONS)
                .map(|(name, _)| ((*name).to_owned(), (*name).to_owned())).collect();
            all_controls.extend((0..custom_count).map(|slot| {
                let name = format!("custom_{slot}");
                (name.clone(), name)
            }));
            all_controls.extend((0..self.screens.touch.mod_buttons.len()).map(|slot| {
                let layout_name = format!("mod_{slot}");
                let card_name = mod_buttons::placement_name(&self.screens.touch.mod_buttons, &layout_name)
                    .unwrap_or_else(|| layout_name.clone());
                (layout_name, card_name)
            }));
            let visible = all_controls.into_iter()
                .filter_map(|(layout_name, card_name)| (!hidden_cards.contains(&card_name)).then_some(layout_name))
                .collect();
            layout.set_active_layer_visibility(visible);
            {
                for placement in result.placements {
                    if let Some(position) = placement.position {
                        let factory = self
                            .screens
                            .touch
                            .base
                            .as_ref()
                            .zip(self.screens.touch.base_viewport)
                            .and_then(|(base, (content, px, _))| {
                                base.hits
                                    .iter()
                                    .find(|hit| {
                                        hit.pressed
                                            .as_deref()
                                            .and_then(|p| p.strip_prefix("cinnabar.touch."))
                                            .and_then(|name| {
                                                mod_buttons::placement_name(
                                                    &self.screens.touch.mod_buttons,
                                                    name,
                                                )
                                            })
                                            .as_deref()
                                            == Some(placement.id.as_str())
                                    })
                                    .map(|hit| {
                                        [hit.rect.x, hit.rect.y].into_iter().enumerate().all(
                                            |(axis, at)| {
                                                let size =
                                                    if axis == 0 { hit.rect.w } else { hit.rect.h };
                                                let travel =
                                                    (f64::from(content[axis] / px) - size).max(0.);
                                                (f64::from(position[axis]) * travel - at).abs()
                                                    < 0.01
                                            },
                                        )
                                    })
                            });
                        if factory != Some(true) || placement.scale != 1. {
                            layout.set_scaled(&placement.id, position, placement.scale);
                        }
                    }
                }
            }
            layout
        });
        self.close_touch_editor();
        Some(layout)
    }
}

/// Editor captions of the authored controls.
fn builtin_label(name: &str) -> &str {
    match name {
        "joystick" => "Joystick",
        "dpad" => "D-Pad",
        "menu" => "Pause",
        "chat" => "Chat",
        "utilities" => "Menu",
        "jump" => "Jump",
        "sprint" => "Sprint",
        "sneak" => "Sneak",
        "attack" => "Attack",
        "use" => "Use",
        _ => name,
    }
}
