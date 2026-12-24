//! Per-finger capture for on-screen touch controls; the UI layout supplies each control's rectangle.

use crate::{MAX_TOUCH_CONTACTS, TouchContact, touch};

/// Normalized viewport distance an action-button finger must move before drag-to-look engages.
pub const ACTION_BUTTON_DRAG_DEADZONE: f32 = 0.012;

/// A control's activation rectangle in normalized viewport coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchBounds {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl TouchBounds {
    fn contains(self, position: [f32; 2]) -> bool {
        (0..2).all(|axis| self.min[axis] <= position[axis] && position[axis] <= self.max[axis])
    }

    fn valid(self) -> bool {
        (0..2).all(|axis| {
            self.min[axis].is_finite()
                && self.max[axis].is_finite()
                && self.min[axis] < self.max[axis]
        })
    }

    /// Offset from the centre in half-extents, positive Y up, clamped to the unit circle.
    fn joystick_deflection(self, position: [f32; 2]) -> [f32; 2] {
        let mut delta = [0.0; 2];
        for (axis, value) in delta.iter_mut().enumerate() {
            let radius = (self.max[axis] - self.min[axis]) * 0.5;
            *value = (position[axis] - (self.min[axis] + radius)) / radius;
        }
        delta[1] = -delta[1];
        let magnitude = delta[0].hypot(delta[1]);
        if magnitude > 1.0 {
            delta = [delta[0] / magnitude, delta[1] / magnitude];
        }
        delta
    }

    /// The D-pad cell under `position` as (column, row) from the top left, in thirds.
    fn dpad_cell(self, position: [f32; 2]) -> [u8; 2] {
        std::array::from_fn(|axis| {
            let fraction = (position[axis] - self.min[axis]) / (self.max[axis] - self.min[axis]);
            (fraction * 3.0).clamp(0.0, 2.0) as u8
        })
    }
}

/// The digital direction of a D-pad cell, positive Y forward. The forward diagonals in the top
/// corners only steer a finger already moving forward, as they appear only while forward is held.
fn dpad_direction([column, row]: [u8; 2], moving_forward: bool) -> [f32; 2] {
    match (column, row) {
        (1, 0) => [0.0, 1.0],
        (0, 0) | (2, 0) if moving_forward => [f32::from(column) - 1.0, 1.0],
        (0, 1) => [-1.0, 0.0],
        (2, 1) => [1.0, 0.0],
        (1, 2) => [0.0, -1.0],
        _ => [0.0; 2],
    }
}

/// The control under a finger when it went down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchControlRegion {
    pub hit_id: u16,
    pub bounds: TouchBounds,
}

/// A completed directional swipe, classified from the finger's original control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TouchSwipe {
    pub contact_id: u64,
    pub hit_id: u16,
    pub direction: TouchSwipeDirection,
}

/// Direction of a completed swipe in screen coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TouchSwipeDirection { Up, Down, Left, Right }

/// Minimum normalized viewport displacement required to classify a swipe.
pub const SWIPE_DEADZONE: f32 = 0.045;

#[derive(Clone, Debug)]
struct CapturedContact {
    contact_id: u64,
    activity_sequence: u64,
    position: [f32; 2],
    start_position: [f32; 2],
    drag_origin: [f32; 2],
    drag_look_active: bool,
    pulse_on_lift: bool,
    look_delta: [f32; 2],
    region: Option<TouchControlRegion>,
    /// A D-pad finger's current direction, which latches forward for the diagonals.
    dpad: [f32; 2],
}

/// Each finger keeps the control it pressed until release, so sliding never changes control.
#[derive(Clone, Debug, Default)]
pub struct TouchControlState {
    contacts: Vec<CapturedContact>,
    completed_swipes: Vec<TouchSwipe>,
}

impl TouchControlState {
    /// Captures a new finger; `None` (or a second finger on the stick or look surface) tracks it
    /// without a control for its whole lifetime. Returns whether it captured a control.
    pub fn begin(
        &mut self,
        contact_id: u64,
        position: [f32; 2],
        activity_sequence: u64,
        region: Option<TouchControlRegion>,
    ) -> bool {
        if self.contacts.len() >= MAX_TOUCH_CONTACTS
            || self
                .contacts
                .iter()
                .any(|held| held.contact_id == contact_id)
        {
            return false;
        }
        let region = region.filter(|region| {
            valid_position(position)
                && region.hit_id != 0
                && region.bounds.valid()
                && region.bounds.contains(position)
                && (!matches!(
                    region.hit_id,
                    touch::JOYSTICK | touch::DPAD | touch::LOOK_SURFACE
                ) || !self.contacts.iter().any(|held| {
                    held.region
                        .is_some_and(|other| other.hit_id == region.hit_id)
                }))
        });
        let mut contact = CapturedContact {
            contact_id,
            activity_sequence,
            position,
            start_position: position,
            drag_origin: position,
            drag_look_active: false,
            pulse_on_lift: true,
            look_delta: [0.0; 2],
            region,
            dpad: [0.0; 2],
        };
        contact.steer_dpad();
        self.contacts.push(contact);
        region.is_some()
    }

    /// Moves a tracked finger, accumulating look motion; an invalid position releases it.
    pub fn move_to(&mut self, contact_id: u64, position: [f32; 2], activity_sequence: u64) -> bool {
        if !valid_position(position) {
            self.release(contact_id);
            return false;
        }
        let Some(contact) = self
            .contacts
            .iter_mut()
            .find(|contact| contact.contact_id == contact_id)
        else {
            return false;
        };
        if position != contact.position {
            match contact.region.map(|region| region.hit_id) {
                Some(touch::LOOK_SURFACE) => contact.add_look_motion(position),
                Some(hit_id) if touch::is_drag_look_button(hit_id) => {
                    contact.add_button_look(position);
                }
                _ => {}
            }
            contact.position = position;
            contact.activity_sequence = activity_sequence;
            contact.steer_dpad();
        }
        contact.region.is_some()
    }

    /// Cancels a contact without completing a tap or recognizing a swipe.
    pub fn release(&mut self, contact_id: u64) {
        if let Some(index) = self.contacts.iter().position(|contact| contact.contact_id == contact_id) {
            let contact = self.contacts.remove(index);
            if contact.region.is_some_and(|region| region.hit_id == touch::LOOK_SURFACE) {
                self.reset_button_look();
            }
        }
    }

    /// Drops every finger and pending look motion, as on focus or input-context loss.
    pub fn clear(&mut self) {
        self.contacts.clear();
        self.completed_swipes.clear();
    }

    /// Completed swipe gestures since the previous read, preserving multi-touch order.
    pub fn take_swipes(&mut self) -> Vec<TouchSwipe> {
        std::mem::take(&mut self.completed_swipes)
    }

    /// Frees a finger's id and returns its final sample. Action buttons only pulse for
    /// taps that ended before the first sample, never for a drag or an already routed hold.
    pub fn end(&mut self, contact_id: u64) -> Option<TouchContact> {
        let index = self
            .contacts
            .iter()
            .position(|contact| contact.contact_id == contact_id)?;
        let mut contact = self.contacts.remove(index);
        let region = contact.region?;
        if region.hit_id == touch::LOOK_SURFACE {
            self.reset_button_look();
        }
        // Only ordinary action controls may become swipe sources. Joysticks, D-pads and
        // look surfaces retain their established drag semantics.
        if !matches!(region.hit_id, touch::JOYSTICK | touch::DPAD | touch::LOOK_SURFACE)
        {
            let delta = [
                contact.position[0] - contact.start_position[0],
                contact.position[1] - contact.start_position[1],
            ];
            let distance = delta[0].hypot(delta[1]);
            if distance >= SWIPE_DEADZONE {
                let direction = if delta[0].abs() > delta[1].abs() {
                    if delta[0] < 0.0 { TouchSwipeDirection::Left } else { TouchSwipeDirection::Right }
                } else if delta[1] < 0.0 {
                    TouchSwipeDirection::Up
                } else {
                    TouchSwipeDirection::Down
                };
                self.completed_swipes.push(TouchSwipe {
                    contact_id: contact.contact_id,
                    hit_id: region.hit_id,
                    direction,
                });
            }
        }
        if !contact.pulse_on_lift {
            return None;
        }
        sample_contact(&mut contact)
    }

    /// Captured fingers as contacts; look motion is consumed once, stick deflection stays held.
    pub fn sample(&mut self) -> Vec<TouchContact> {
        if self.contacts.iter().any(|held| {
            held.region
                .is_some_and(|region| region.hit_id == touch::LOOK_SURFACE)
        }) {
            self.reset_button_look();
        }
        self.contacts
            .iter_mut()
            .filter_map(sample_contact)
            .collect()
    }

    /// Discard motion owned by the look surface without turning a button drag back into a tap.
    fn reset_button_look(&mut self) {
        for held in &mut self.contacts {
            if held
                .region
                .is_some_and(|region| touch::is_drag_look_button(region.hit_id))
            {
                held.drag_origin = held.position;
                held.drag_look_active = false;
                held.look_delta = [0.0; 2];
            }
        }
    }
}

impl CapturedContact {
    /// Adds the change since the previous touch sample.
    fn add_look_motion(&mut self, position: [f32; 2]) {
        for (axis, value) in position.into_iter().enumerate() {
            self.look_delta[axis] += value - self.position[axis];
        }
    }

    /// Emits only movement beyond the deadzone until a button first starts looking.
    fn add_button_look(&mut self, position: [f32; 2]) {
        if self.drag_look_active {
            self.add_look_motion(position);
            return;
        }
        let offset = [
            position[0] - self.drag_origin[0],
            position[1] - self.drag_origin[1],
        ];
        let distance = offset[0].hypot(offset[1]);
        if distance > ACTION_BUTTON_DRAG_DEADZONE {
            self.drag_look_active = true;
            self.pulse_on_lift = false;
            let scale = (distance - ACTION_BUTTON_DRAG_DEADZONE) / distance;
            for (axis, delta) in offset.into_iter().enumerate() {
                self.look_delta[axis] += delta * scale;
            }
        }
    }

    /// Follows a D-pad finger to the cell under it.
    fn steer_dpad(&mut self) {
        if let Some(region) = self.region.filter(|region| region.hit_id == touch::DPAD) {
            let cell = region.bounds.dpad_cell(self.position);
            self.dpad = dpad_direction(cell, self.dpad[1] > 0.0);
        }
    }
}

fn sample_contact(contact: &mut CapturedContact) -> Option<TouchContact> {
    let region = contact.region?;
    if touch::is_drag_look_button(region.hit_id) {
        contact.pulse_on_lift = false;
    }
    let delta = match region.hit_id {
        touch::JOYSTICK => region.bounds.joystick_deflection(contact.position),
        touch::DPAD => contact.dpad,
        hit_id if touch::is_look_source(hit_id) => std::mem::take(&mut contact.look_delta),
        _ => [0.0; 2],
    };
    Some(TouchContact {
        contact_id: contact.contact_id,
        activity_sequence: contact.activity_sequence,
        position: contact.position,
        delta,
        hit_id: Some(region.hit_id),
    })
}

fn valid_position(position: [f32; 2]) -> bool {
    position
        .iter()
        .all(|axis| axis.is_finite() && (0.0..=1.0).contains(axis))
}

#[cfg(test)]
mod swipe_tests {
    use super::*;

    fn action_region(hit_id: u16) -> TouchControlRegion {
        TouchControlRegion {
            hit_id,
            bounds: TouchBounds { min: [0.0, 0.0], max: [1.0, 1.0] },
        }
    }

    #[test]
    fn completed_swipe_is_classified_from_its_start_and_end() {
        let mut state = TouchControlState::default();
        assert!(state.begin(1, [0.5, 0.8], 1, Some(action_region(touch::JUMP))));
        assert!(state.move_to(1, [0.5, 0.2], 2));
        let _ = state.end(1);
        assert_eq!(state.take_swipes(), [TouchSwipe {
            contact_id: 1,
            hit_id: touch::JUMP,
            direction: TouchSwipeDirection::Up,
        }]);
        assert!(state.take_swipes().is_empty());
    }

    #[test]
    fn short_movement_remains_a_tap_not_a_swipe() {
        let mut state = TouchControlState::default();
        assert!(state.begin(1, [0.5, 0.5], 1, Some(action_region(touch::ATTACK))));
        assert!(state.move_to(1, [0.51, 0.5], 2));
        assert!(state.end(1).is_some());
        assert!(state.take_swipes().is_empty());
    }

    #[test]
    fn cancelled_contact_does_not_dispatch_a_swipe() {
        let mut state = TouchControlState::default();
        assert!(state.begin(1, [0.5, 0.8], 1, Some(action_region(touch::JUMP))));
        state.move_to(1, [0.5, 0.2], 2);
        state.release(1);
        assert!(state.take_swipes().is_empty());
    }

    #[test]
    fn simultaneous_contacts_keep_independent_swipe_directions() {
        let mut state = TouchControlState::default();
        assert!(state.begin(1, [0.5, 0.8], 1, Some(action_region(touch::JUMP))));
        assert!(state.begin(2, [0.2, 0.5], 2, Some(action_region(touch::USE))));
        state.move_to(1, [0.5, 0.2], 3);
        state.move_to(2, [0.8, 0.5], 4);
        state.end(1);
        state.end(2);
        assert_eq!(state.take_swipes(), [
            TouchSwipe { contact_id: 1, hit_id: touch::JUMP, direction: TouchSwipeDirection::Up },
            TouchSwipe { contact_id: 2, hit_id: touch::USE, direction: TouchSwipeDirection::Right },
        ]);
    }
}

#[cfg(test)]
mod tests;
