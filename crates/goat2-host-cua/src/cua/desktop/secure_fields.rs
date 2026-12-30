//! What the host knows about the password fields of each window. Every picture is masked from it.
//!
//! A refused picture, a new driver and a new target of the window leave it alone. Only a newer tree read
//! drops a field.

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::frames::{Rect, window_origin};
use super::observe::entries_of;
use crate::cua::pid_ownership::inspect_live_pid;
use crate::cua::private_mode::{RedactRect, secure_elements};

#[derive(Debug, Clone, PartialEq)]
struct Field {
    /// None when the read did not say where the field was.
    place: Option<Place>,
    owner: Owner,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    /// In window points.
    rect: RedactRect,
    size: (f64, f64),
    /// Where the window was last seen, when the read itself did not say where it was. The place holds
    /// only while the window still stands there.
    corner: Option<(f64, f64)>,
}

/// When the window's process started. Without that, the driver generation: a later one cannot tell
/// whether the window still belongs to the same process.
type Owner = (Option<u64>, u64);

fn owner_of(pid: u64, generation: u64) -> Owner {
    let process = u32::try_from(pid).ok().and_then(inspect_live_pid);
    process.map_or((None, generation), |p| (Some(p.start_time_us), 0))
}

impl Place {
    fn holds(&self, window: Option<Rect>) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= 1.0;
        window.is_none_or(|w| {
            near(self.size.0, w.w)
                && near(self.size.1, w.h)
                && self
                    .corner
                    .is_none_or(|(x, y)| near(x, w.x) && near(y, w.y))
        })
    }
}

/// Password fields by (pid, window id).
#[derive(Debug, Default)]
pub struct SecureFields(HashMap<(u64, u64), Vec<Field>>);

impl SecureFields {
    /// Takes over what a read lists. A `partial` one, such as a picture, rules no field out. `last_seen`
    /// is where the window was before the read.
    pub fn note(
        &mut self,
        window: (u64, u64),
        generation: u64,
        state: &Map<String, Value>,
        partial: bool,
        last_seen: Option<Rect>,
    ) {
        let listed = state.get("elements").and_then(Value::as_array);
        if !partial && listed.is_some_and(|all| !all.is_empty()) {
            self.0.remove(&window);
        }
        let mut found = secure_elements(state).peekable();
        if found.peek().is_some() {
            let own = window_origin(&entries_of(state));
            let owner = owner_of(window.0, generation);
            let known = self.0.entry(window).or_default();
            for (_, rect) in found {
                let place = rect.zip(own.or(last_seen)).map(|(rect, w)| Place {
                    rect: RedactRect {
                        x: rect.x - w.x,
                        y: rect.y - w.y,
                        ..rect
                    },
                    size: (w.w, w.h),
                    corner: own.is_none().then_some((w.x, w.y)),
                });
                let field = Field { place, owner };
                if !known.contains(&field) {
                    known.push(field);
                }
            }
        }
        // A process that ended took its windows along.
        self.0.retain(|(pid, _), known| {
            known.retain(|f| f.owner.0.is_none() || f.owner == owner_of(*pid, 0));
            !known.is_empty()
        });
    }

    /// The masks for a picture of the window, which stands at `now` in it, and whether a field has no
    /// proven place there.
    pub fn masks(
        &self,
        window: (u64, u64),
        generation: u64,
        now: Option<Rect>,
    ) -> (Vec<RedactRect>, bool) {
        let (mut masks, mut unknown) = (Vec::new(), false);
        let Some(known) = self.0.get(&window) else {
            return (masks, unknown);
        };
        let owner = owner_of(window.0, generation);
        for field in known {
            match field.place.filter(|p| field.owner == owner && p.holds(now)) {
                Some(place) => masks.push(place.rect),
                None => unknown = true,
            }
        }
        (masks, unknown)
    }
}
