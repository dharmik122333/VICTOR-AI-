//! Pure OS-neutral overlay state, placement metrics, and secure-field checks
//! shared by the Windows Direct2D Guide overlay (`win::overlay`) and unit tests.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use freefall_client_core::backend::Overlay;
use freefall_client_core::draw::{
    self, DrawBoard, DrawItem, DrawPlacement, DrawShape, DrawSpec, LIFE_S, MAX_ON_SCREEN,
};
use freefall_client_core::plan::Mapping;
use freefall_client_core::protocol::{DrawBy, DrawEvent, DrawKind, InkDraw, InkShape};

#[derive(Debug, Clone)]
pub struct InkOverlayItem {
    pub ink: InkDraw,
    pub mapping: Option<Mapping>,
    pub created_s: f64,
    pub ttl_s: f64,
}

#[derive(Debug)]
pub struct OverlayState {
    pub board: DrawBoard,
    pub ink: Vec<InkOverlayItem>,
    pub visible_in_capture: bool,
    pub secure_rects: Vec<[f64; 4]>,
    pub pending_events: Vec<DrawEvent>,
    started: Instant,
    dirty: bool,
}

impl Default for OverlayState {
    fn default() -> Self {
        Self {
            board: DrawBoard::default(),
            ink: Vec::new(),
            visible_in_capture: false,
            secure_rects: Vec::new(),
            pending_events: Vec::new(),
            started: Instant::now(),
            dirty: false,
        }
    }
}

pub fn rects_intersect(a: [f64; 4], b: [f64; 4]) -> bool {
    a[2] > 0.0
        && a[3] > 0.0
        && b[2] > 0.0
        && b[3] > 0.0
        && a[0] < b[0] + b[2]
        && a[0] + a[2] > b[0]
        && a[1] < b[1] + b[3]
        && a[1] + a[3] > b[1]
}

/// Control point for a gentle curved arrow between `a` and `b`.
pub fn arrow_control_point(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let mx = (a[0] + b[0]) * 0.5;
    let my = (a[1] + b[1]) * 0.5;
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
    let offset = (dist * 0.16).clamp(10.0, 46.0);
    let nx = -dy / dist;
    let ny = dx / dist;
    [mx + nx * offset, my + ny * offset]
}

/// Compute clamped card box `[x, y, w, h]` inside `screen_bounds`.
pub fn card_box(item: &DrawItem, screen_bounds: [f64; 4]) -> [f64; 4] {
    let [sx, sy, sw, sh] = screen_bounds;
    let is_answer = item.spec.shape == DrawShape::Answer;
    let w = if is_answer { 380.0_f64 } else { 260.0_f64 }.min((sw - 24.0).max(160.0));
    let lines = item
        .spec
        .text
        .as_deref()
        .map(|t| {
            let chars_per_line = if is_answer { 48.0 } else { 32.0 };
            t.lines()
                .map(|l| ((l.chars().count() as f64) / chars_per_line).ceil().max(1.0))
                .sum::<f64>()
        })
        .unwrap_or(1.0);
    let h = if is_answer {
        (56.0 + lines * 18.0).clamp(96.0, (sh - 48.0).min(420.0))
    } else {
        (44.0 + lines * 17.0).clamp(64.0, (sh - 48.0).min(260.0))
    };
    let mut x = item.placement.anchor[0];
    let mut y = item.placement.anchor[1];
    if is_answer && item.spec.nums.is_empty() && item.spec.element.is_none() {
        x = sx + (sw - w) * 0.5;
        y = sy + 48.0;
    }
    x = x.clamp(sx + 12.0, (sx + sw - w - 12.0).max(sx + 12.0));
    y = y.clamp(sy + 12.0, (sy + sh - h - 12.0).max(sy + 12.0));
    [x, y, w, h]
}

impl OverlayState {
    pub fn now_s(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn take_dirty(&mut self) -> bool {
        let was = self.dirty;
        self.dirty = false;
        was
    }

    pub fn is_empty(&self) -> bool {
        self.board.items.is_empty() && self.ink.is_empty()
    }

    pub fn apply_at(
        &mut self,
        spec: &DrawSpec,
        placement: Option<&DrawPlacement>,
        element_rect: Option<[f64; 4]>,
        mapping: Option<&Mapping>,
        bounds: Option<[f64; 4]>,
        now_s: f64,
    ) -> Result<(), String> {
        if spec.shape == DrawShape::Erase {
            if self.board.paused {
                return Err("draw_paused: the user turned drawing off".into());
            }
            if let Some(id) = &spec.id {
                self.board.erase_id(id);
            } else if let Some(p) = placement {
                self.board.erase_rect(p.rect);
            }
            self.dirty = true;
            return Ok(());
        }
        let place = placement
            .cloned()
            .or_else(|| draw::place(spec, mapping, element_rect, bounds))
            .ok_or_else(|| "no_frame_mapping: could not place drawing".to_string())?;
        if self.secure_rects.iter().any(|r| rects_intersect(place.rect, *r)) {
            return Err("draw_secure_field: cannot draw over a secure field".into());
        }
        let _ = self.board.add(spec.clone(), place, element_rect.is_some(), now_s)?;
        self.dirty = true;
        Ok(())
    }

    pub fn clear_at(&mut self, by_user: bool) -> Option<Vec<String>> {
        let had_any = !self.board.items.is_empty() || !self.ink.is_empty();
        if !had_any {
            return None;
        }
        let ids = self.board.clear();
        self.ink.clear();
        self.dirty = true;
        if by_user { Some(ids) } else { Some(Vec::new()) }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.board.paused == paused {
            return;
        }
        self.board.paused = paused;
        if paused {
            let _ = self.board.clear();
            self.ink.clear();
        }
        self.dirty = true;
        self.pending_events.push(DrawEvent {
            kind: if paused { DrawKind::Paused } else { DrawKind::Resumed },
            ids: None,
            by: Some(DrawBy::User),
        });
    }

    pub fn expire_at(&mut self, now_s: f64) -> bool {
        let board_changed = self.board.expire(now_s);
        let ink_before = self.ink.len();
        self.ink.retain(|it| now_s - it.created_s < it.ttl_s);
        let ink_changed = self.ink.len() != ink_before;
        // Fade animation requires redraws during the final fade window.
        let fading = self
            .board
            .items
            .iter()
            .any(|it| !it.spec.keep && (now_s - it.created_s) >= (LIFE_S - 0.9));
        if board_changed || ink_changed || fading {
            self.dirty = true;
        }
        board_changed || ink_changed
    }
}

/// Callback checking whether a screen rectangle overlaps a focused password/PIN field.
pub type SecureFocusCheck = Arc<dyn Fn(&[f64; 4]) -> bool + Send + Sync>;

/// Pure in-memory/headless `Overlay` implementation (also shared with Win32 thread).
#[derive(Clone, Default)]
pub struct SharedOverlay {
    pub state: Arc<Mutex<OverlayState>>,
    notify_redraw: Option<Arc<dyn Fn() + Send + Sync>>,
    notify_visibility: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    check_secure_focus: Option<SecureFocusCheck>,
}

impl SharedOverlay {
    pub fn new(state: Arc<Mutex<OverlayState>>) -> Self {
        Self {
            state,
            notify_redraw: None,
            notify_visibility: None,
            check_secure_focus: None,
        }
    }

    pub fn with_hooks(
        state: Arc<Mutex<OverlayState>>,
        notify_redraw: impl Fn() + Send + Sync + 'static,
        notify_visibility: impl Fn(bool) + Send + Sync + 'static,
        check_secure_focus: impl Fn(&[f64; 4]) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            state,
            notify_redraw: Some(Arc::new(notify_redraw)),
            notify_visibility: Some(Arc::new(notify_visibility)),
            check_secure_focus: Some(Arc::new(check_secure_focus)),
        }
    }

    fn redraw(&self) {
        if let Some(cb) = &self.notify_redraw {
            cb();
        }
    }
}

impl Overlay for SharedOverlay {
    fn apply(
        &mut self,
        spec: &DrawSpec,
        placement: Option<&DrawPlacement>,
        element_rect: Option<[f64; 4]>,
        mapping: Option<&Mapping>,
        bounds: Option<[f64; 4]>,
    ) -> Result<(), String> {
        let candidate = placement.cloned().or_else(|| draw::place(spec, mapping, element_rect, bounds));
        if spec.shape != DrawShape::Erase
            && let Some(place) = &candidate
            && let Some(chk) = &self.check_secure_focus
            && chk(&place.rect)
        {
            return Err("draw_secure_field: cannot draw over a password or secure field".into());
        }
        {
            let mut st = self.state.lock().map_err(|_| "overlay lock poisoned".to_string())?;
            let now = st.now_s();
            st.apply_at(spec, candidate.as_ref(), element_rect, mapping, bounds, now)?;
        }
        self.redraw();
        Ok(())
    }

    fn apply_ink(&mut self, ink: &InkDraw, mapping: Option<&Mapping>) {
        if let Ok(mut st) = self.state.lock() {
            if ink.shape == InkShape::Clear {
                st.ink.clear();
            } else {
                let now = st.now_s();
                let ttl_s = ink.ttl_ms.unwrap_or(5000) as f64 / 1000.0;
                while st.ink.len() >= MAX_ON_SCREEN {
                    st.ink.remove(0);
                }
                st.ink.push(InkOverlayItem {
                    ink: ink.clone(),
                    mapping: mapping.copied(),
                    created_s: now,
                    ttl_s,
                });
            }
            st.dirty = true;
        }
        self.redraw();
    }

    fn clear(&mut self, by_user: bool) -> Option<Vec<String>> {
        let out = self.state.lock().ok().and_then(|mut st| st.clear_at(by_user));
        if out.is_some() {
            self.redraw();
        }
        out
    }

    fn set_visible(&mut self, visible: bool) {
        if let Ok(mut st) = self.state.lock() {
            st.visible_in_capture = visible;
        }
        if let Some(cb) = &self.notify_visibility {
            cb(visible);
        }
    }

    fn is_paused(&self) -> bool {
        self.state.lock().map(|st| st.board.paused).unwrap_or(false)
    }

    fn set_paused(&mut self, paused: bool) {
        if let Ok(mut st) = self.state.lock() {
            st.set_paused(paused);
        }
        self.redraw();
    }

    fn tick(&mut self) -> Vec<DrawEvent> {
        let (events, need_redraw) = if let Ok(mut st) = self.state.lock() {
            let now = st.now_s();
            st.expire_at(now);
            let dirty = st.dirty;
            (std::mem::take(&mut st.pending_events), dirty)
        } else {
            (Vec::new(), false)
        };
        if need_redraw {
            self.redraw();
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freefall_client_core::draw::DrawCmd;

    #[test]
    fn secure_field_blocks_intersecting_drawings() {
        let mut st = OverlayState::default();
        st.secure_rects.push([100.0, 100.0, 200.0, 32.0]);
        let m = Mapping {
            region: [0.0, 0.0, 1280.0, 800.0],
            frame: [1280, 800],
        };
        let Some(DrawCmd::Draw(box_on_pw)) = draw::parse_draw("box 120 90 100 40").unwrap() else {
            panic!("parse");
        };
        let err = st
            .apply_at(&box_on_pw, None, None, Some(&m), Some(m.region), 0.1)
            .unwrap_err();
        assert!(err.starts_with("draw_secure_field"), "{err}");

        let Some(DrawCmd::Draw(safe_box)) = draw::parse_draw("box 10 10 40 40").unwrap() else {
            panic!("parse");
        };
        st.apply_at(&safe_box, None, None, Some(&m), Some(m.region), 0.2)
            .unwrap();
        assert_eq!(st.board.items.len(), 1);
    }

    #[test]
    fn pause_clears_and_emits_event() {
        let state = Arc::new(Mutex::new(OverlayState::default()));
        let mut ov = SharedOverlay::new(state);
        let Some(DrawCmd::Draw(b)) = draw::parse_draw("box 10 10 50 50 @one").unwrap() else {
            panic!("parse");
        };
        let m = Mapping {
            region: [0.0, 0.0, 1280.0, 800.0],
            frame: [1280, 800],
        };
        ov.apply(&b, None, None, Some(&m), Some(m.region)).unwrap();
        ov.set_paused(true);
        let evs = ov.tick();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, DrawKind::Paused);
        assert!(ov.apply(&b, None, None, Some(&m), Some(m.region)).unwrap_err().contains("draw_paused"));
    }
}
