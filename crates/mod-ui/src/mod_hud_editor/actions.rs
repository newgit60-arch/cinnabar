//! Studio toolbar actions that do not capture a pointer gesture.

use super::*;
use ui::mod_panel::{Control, Event};

impl HudEditor {
    /// Routes a bounded surface action; `None` leaves card capture to pointer input.
    pub(super) fn action(&mut self, action: &str, controls: &mut [Control]) -> Option<Vec<Event>> {
        if let Some(index) = action
            .strip_prefix("hud.control:")
            .and_then(|s| s.parse::<usize>().ok())
        {
            self.cancel_pointer_input();
            let control = controls.get_mut(index)?;
            let value = match control {
                Control::Button { .. } => 1.,
                Control::Toggle { value, .. } => {
                    *value = !*value;
                    f32::from(u8::from(*value))
                }
                _ => return Some(Vec::new()),
            };
            return Some(vec![Event {
                id: control.id().to_owned(),
                value,
            }]);
        }
        match action {
            "hud.bind" | "hud.swipe_up" | "hud.swipe_down" | "hud.swipe_left" | "hud.swipe_right"
            | "hud.layer_next" | "hud.layer_add" | "hud.layer_delete" | "hud.layer_switch" => {
                self.cancel_pointer_input();
                self.host_action = Some(action.to_owned());
            }
            "hud.add_custom" => {
                self.cancel_pointer_input();
                self.settle_anchor_motion();
                if self.draft.cards.len() < ui::mod_hud::MAX_HUD_CARDS {
                    let slot = (0..22).find(|slot| {
                        !self.draft.cards.iter().any(|card| card.id == format!("custom_{slot}"))
                    });
                    if let Some(slot) = slot {
                        self.draft.cards.push(ui::mod_hud::Card {
                            id: format!("custom_{slot}"),
                            editor_label: format!("Button {}", slot + 1),
                            editor_size: Some([44., 32.]),
                            anchor: ui::mod_hud::Anchor::Center,
                            position: Some([0.5, 0.5]),
                            reset_anchor: Some(ui::mod_hud::Anchor::Center),
                            reset_offset: Some([0., 0.]),
                            reset_scale: Some(1.),
                            ..Default::default()
                        });
                        self.selected = Some(self.draft.cards.len() - 1);
                        self.catalog = None;
                        self.data_dirty = true;
                        self.checkpoint();
                    }
                }
            }
            "hud.delete_custom" => {
                self.cancel_pointer_input();
                self.settle_anchor_motion();
                if let Some(index) = self.draft.cards.iter().rposition(|card| card.id.starts_with("custom_")) {
                    self.draft.cards.remove(index);
                    self.selected = None;
                    self.catalog = None;
                    self.data_dirty = true;
                    self.checkpoint();
                }
            }
            "hud.grid" | "hud.snap" => {
                self.cancel_drag();
                if action == "hud.grid" {
                    self.grid = !self.grid;
                } else {
                    self.snap = !self.snap;
                }
                self.data_dirty = true;
            }
            "hud.undo" => self.step_history(false),
            "hud.redo" => self.step_history(true),
            "hud.scale_down" | "hud.scale_up" => {
                self.cancel_pointer_input();
                self.settle_anchor_motion();
                if let Some(index) = self.selected {
                    let [min_scale, max_scale] = self.draft.scale_bounds();
                    let card = &mut self.draft.cards[index];
                    let scale = (card.scale
                        + if action == "hud.scale_up" {
                            0.05
                        } else {
                            -0.05
                        })
                    .clamp(min_scale, max_scale);
                    if card.scale != scale {
                        card.scale = scale;
                        self.catalog = None;
                        self.data_dirty = true;
                        self.checkpoint();
                    }
                }
            }
            _ => {
                let (kind, index) = action.strip_prefix("hud.")?.split_once(':')?;
                let index = index.parse::<usize>().ok()?;
                match kind {
                    "select" if index < self.draft.cards.len() => {
                        self.cancel_pointer_input();
                        self.selected = Some(index);
                        self.data_dirty = true;
                    }
                    "visibility" if index < self.draft.cards.len() => {
                        self.cancel_pointer_input();
                        self.settle_anchor_motion();
                        let card = &self.draft.cards[index];
                        if !self.hidden.remove(&card.id) {
                            self.hidden.insert(card.id.clone());
                            self.toast =
                                motion::Toast::new(format!("{} hidden", card.editor_name()));
                        } else {
                            self.toast = Default::default();
                        }
                        self.data_dirty = true;
                        self.checkpoint();
                    }
                    "anchor" => {
                        self.cancel_pointer_input();
                        let anchor = *ui::mod_hud::Anchor::ALL.get(index)?;
                        if let Some(index) = self.selected {
                            let from = self.card_origin(index);
                            let card = &mut self.draft.cards[index];
                            card.anchor = anchor;
                            card.offset = anchor.editor_offset(EDITOR_MARGIN as f32);
                            card.position = None;
                            self.anchor_motion = Some(motion::AnchorMotion::new(index, from));
                            self.data_dirty = true;
                            self.checkpoint();
                        }
                    }
                    _ => return None,
                }
            }
        }
        Some(Vec::new())
    }
}


#[cfg(test)]
mod custom_touch_button_tests {
    use super::*;

    #[test]
    fn add_and_delete_actions_edit_only_custom_cards() {
        let mut editor = HudEditor::new(&Hud {
            scale_range: Some([0.5, 2.0]),
            ..Hud::default()
        }).unwrap();
        editor.action("hud.add_custom", &mut []).unwrap();
        assert_eq!(editor.draft().cards.len(), 1);
        assert_eq!(editor.draft().cards[0].id, "custom_0");
        editor.action("hud.add_custom", &mut []).unwrap();
        assert_eq!(editor.draft().cards[1].id, "custom_1");
        editor.action("hud.delete_custom", &mut []).unwrap();
        assert_eq!(editor.draft().cards.len(), 1);
        assert_eq!(editor.draft().cards[0].id, "custom_0");
    }

    #[test]
    fn touch_mapping_and_layer_actions_are_forwarded_to_the_host() {
        let mut editor = HudEditor::new(&Hud {
            cards: vec![ui::mod_hud::Card { id: "jump".into(), ..Default::default() }],
            scale_range: Some([0.5, 2.0]),
            ..Hud::default()
        }).unwrap();
        editor.action("hud.bind", &mut []).unwrap();
        assert_eq!(editor.take_host_action().as_deref(), Some("hud.bind"));
        editor.action("hud.swipe_left", &mut []).unwrap();
        assert_eq!(editor.take_host_action().as_deref(), Some("hud.swipe_left"));
        editor.action("hud.layer_add", &mut []).unwrap();
        assert_eq!(editor.take_host_action().as_deref(), Some("hud.layer_add"));
    }

    #[test]
    fn add_action_respects_custom_button_slot_limit() {
        let cards = (0..22).map(|slot| ui::mod_hud::Card {
            id: format!("custom_{slot}"),
            editor_label: format!("Button {}", slot + 1),
            ..Default::default()
        }).collect();
        let mut editor = HudEditor::new(&Hud {
            cards,
            scale_range: Some([0.5, 2.0]),
            ..Hud::default()
        }).unwrap();
        editor.action("hud.add_custom", &mut []).unwrap();
        assert_eq!(editor.draft().cards.len(), 22);
    }
}
