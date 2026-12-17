//! Win32 transparent click-through Guide / Drawing overlay using Direct2D +
//! DirectWrite + `UpdateLayeredWindow`.
//!
//! Features:
//! - Virtual-desktop layered HWND (`WS_EX_LAYERED | WS_EX_TRANSPARENT |
//!   WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`): never steals focus
//!   and never intercepts clicks.
//! - Capture isolation (`SetWindowDisplayAffinity`): `WDA_EXCLUDEFROMCAPTURE`
//!   when `draw.visible` is off, `WDA_NONE` when on.
//! - Crisp anti-aliased rendering of all Freefall draw shapes (`box`,
//!   `highlight`, `circle`, `ellipse`, `line`, `arrow`, `stroke`, `step`,
//!   `label`, `card`, `text`, `pen`, `marker`, `answer`) and `ink.draw`.
//! - Fails closed on password-focused rectangles (`draw_secure_field`).

use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use freefall_client_core::draw::{DrawItem, DrawShape};
use freefall_client_core::protocol::InkShape;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_LINE_JOIN_ROUND,
    D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1CreateFactory,
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC, SelectObject,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetSystemMetrics, KillTimer, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_HIDE, SW_SHOWNA, SetTimer, SetWindowDisplayAffinity, ShowWindow, TranslateMessage, ULW_ALPHA,
    UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_APP, WM_DESTROY, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::overlay::{OverlayState, SharedOverlay, arrow_control_point, card_box, rects_intersect};

const WM_APP_REDRAW: u32 = WM_APP + 1;
const WM_APP_VISIBILITY: u32 = WM_APP + 2;
const WM_APP_QUIT: u32 = WM_APP + 3;
const FADE_TIMER_ID: usize = 101;

pub struct WinOverlayWindow {
    hwnd_raw: isize,
    thread: Option<thread::JoinHandle<()>>,
    pub shared: SharedOverlay,
}

impl WinOverlayWindow {
    pub fn spawn(visible_in_capture: bool) -> Result<Self, String> {
        let mut init_state = OverlayState::default();
        init_state.visible_in_capture = visible_in_capture;
        let state = Arc::new(Mutex::new(init_state));
        let (tx, rx) = mpsc::sync_channel::<Result<isize, String>>(1);
        let thread_state = Arc::clone(&state);
        let handle = thread::Builder::new()
            .name("freefall-overlay".into())
            .spawn(move || run_overlay_thread(thread_state, visible_in_capture, tx))
            .map_err(|e| format!("overlay thread: {e}"))?;
        let hwnd_raw = rx
            .recv()
            .map_err(|_| "overlay thread exited before initialization".to_string())??;
        let hwnd_redraw = hwnd_raw;
        let hwnd_vis = hwnd_raw;
        let shared = SharedOverlay::with_hooks(
            state,
            move || unsafe {
                let _ = PostMessageW(Some(HWND(hwnd_redraw as _)), WM_APP_REDRAW, WPARAM(0), LPARAM(0));
            },
            move |visible| unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_vis as _)),
                    WM_APP_VISIBILITY,
                    WPARAM(usize::from(visible)),
                    LPARAM(0),
                );
            },
            check_focused_password,
        );
        Ok(Self {
            hwnd_raw,
            thread: Some(handle),
            shared,
        })
    }

    pub fn shared(&self) -> SharedOverlay {
        self.shared.clone()
    }
}

impl Drop for WinOverlayWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd_raw as _)), WM_APP_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn check_focused_password(candidate_rect: &[f64; 4]) -> bool {
    unsafe {
        let uia: IUIAutomation = match CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
            Ok(u) => u,
            Err(_) => return false,
        };
        let Ok(el) = uia.GetFocusedElement() else {
            return false;
        };
        let is_pw = el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false);
        if !is_pw {
            return false;
        }
        if let Ok(r) = el.CurrentBoundingRectangle() {
            let pw_rect = [
                r.left as f64,
                r.top as f64,
                (r.right - r.left) as f64,
                (r.bottom - r.top) as f64,
            ];
            return rects_intersect(*candidate_rect, pw_rect);
        }
        false
    }
}

macro_rules! vec2 {
    ($x:expr, $y:expr) => {{
        let mut p = D2D1_ELLIPSE::default().point;
        p.X = $x;
        p.Y = $y;
        p
    }};
}

struct Renderer {
    d2d: ID2D1Factory,
    target: ID2D1DCRenderTarget,
    stroke_round: ID2D1StrokeStyle,
    fmt_label: IDWriteTextFormat,
    fmt_badge: IDWriteTextFormat,
    fmt_card_hdr: IDWriteTextFormat,
    fmt_card_body: IDWriteTextFormat,
    mem_dc: HDC,
    dib: HBITMAP,
    width: i32,
    height: i32,
}

impl Renderer {
    unsafe fn new(width: i32, height: i32) -> Result<Self, String> {
        unsafe {
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).map_err(|e| format!("D2D factory: {e}"))?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target = d2d
                .CreateDCRenderTarget(&props)
                .map_err(|e| format!("D2D DC target: {e}"))?;
            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 4.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let stroke_round = d2d
                .CreateStrokeStyle(&stroke_props, None)
                .map_err(|e| format!("stroke style: {e}"))?;

            let dw: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map_err(|e| format!("DirectWrite: {e}"))?;
            let fmt_label = dw
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0,
                    w!("en-US"),
                )
                .map_err(|e| format!("fmt_label: {e}"))?;
            let _ = fmt_label.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);

            let fmt_badge = dw
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.5,
                    w!("en-US"),
                )
                .map_err(|e| format!("fmt_badge: {e}"))?;
            let _ = fmt_badge.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = fmt_badge.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let fmt_card_hdr = dw
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    11.5,
                    w!("en-US"),
                )
                .map_err(|e| format!("fmt_card_hdr: {e}"))?;
            let _ = fmt_card_hdr.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = fmt_card_hdr.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);

            let fmt_card_body = dw
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_REGULAR,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0,
                    w!("en-US"),
                )
                .map_err(|e| format!("fmt_card_body: {e}"))?;
            let _ = fmt_card_body.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);

            let mem_dc = CreateCompatibleDC(None);
            let dib = create_bgra_dib(mem_dc, width, height)?;
            let _ = SelectObject(mem_dc, dib.into());
            Ok(Self {
                d2d,
                target,
                stroke_round,
                fmt_label,
                fmt_badge,
                fmt_card_hdr,
                fmt_card_body,
                mem_dc,
                dib,
                width,
                height,
            })
        }
    }

    unsafe fn paint(&self, hwnd: HWND, vx: i32, vy: i32, st: &OverlayState) {
        unsafe {
            let now = st.now_s();
            if st.is_empty() {
                let _ = ShowWindow(hwnd, SW_HIDE);
                return;
            }
            let _ = ShowWindow(hwnd, SW_SHOWNA);
            let bind_rect = RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            };
            if self.target.BindDC(self.mem_dc, &bind_rect).is_err() {
                return;
            }
            self.target.BeginDraw();
            self.target.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let ox = vx as f32;
            let oy = vy as f32;
            let screen_bounds = [vx as f64, vy as f64, self.width as f64, self.height as f64];

            for item in &st.board.items {
                self.draw_item(item, ox, oy, now, screen_bounds);
            }
            for ink_item in &st.ink {
                let age = (now - ink_item.created_s).max(0.0);
                let alpha = ((1.0 - age / ink_item.ttl_s.max(0.1)).clamp(0.0, 1.0)) as f32;
                self.draw_legacy_ink(&ink_item.ink, ink_item.mapping.as_ref(), ox, oy, alpha);
            }

            if self.target.EndDraw(None, None).is_ok() {
                let pt_dst = POINT { x: vx, y: vy };
                let pt_src = POINT { x: 0, y: 0 };
                let size = SIZE {
                    cx: self.width,
                    cy: self.height,
                };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    None,
                    Some(&pt_dst),
                    Some(&size),
                    Some(self.mem_dc),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
            }
        }
    }

    unsafe fn brush(&self, rgba: [u8; 4], alpha_mul: f32) -> Option<ID2D1SolidColorBrush> {
        let color = D2D1_COLOR_F {
            r: rgba[0] as f32 / 255.0,
            g: rgba[1] as f32 / 255.0,
            b: rgba[2] as f32 / 255.0,
            a: (rgba[3] as f32 / 255.0) * alpha_mul,
        };
        unsafe { self.target.CreateSolidColorBrush(&color, None).ok() }
    }

    unsafe fn draw_item(&self, item: &DrawItem, ox: f32, oy: f32, now_s: f64, screen_bounds: [f64; 4]) {
        let alpha = item.opacity(now_s);
        if alpha <= 0.01 {
            return;
        }
        let stroke_w = item.spec.width.unwrap_or(3) as f32;
        let p = &item.placement;
        let r = [
            p.rect[0] as f32 - ox,
            p.rect[1] as f32 - oy,
            p.rect[2] as f32,
            p.rect[3] as f32,
        ];
        unsafe {
            let Some(stroke_brush) = self.brush(item.color, alpha) else {
                return;
            };
            let fill_alpha = if item.spec.shape == DrawShape::Highlight { 0.22 } else { 0.12 };
            let fill_brush = self.brush(item.color, alpha * fill_alpha);

            match item.spec.shape {
                DrawShape::Box | DrawShape::Highlight => {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: d2d_rect(r[0], r[1], r[2], r[3]),
                        radiusX: 8.0,
                        radiusY: 8.0,
                    };
                    if let Some(fb) = &fill_brush {
                        self.target.FillRoundedRectangle(&rr, fb);
                    }
                    self.target.DrawRoundedRectangle(&rr, &stroke_brush, stroke_w, Some(&self.stroke_round));
                }
                DrawShape::Circle | DrawShape::Ellipse => {
                    let el = D2D1_ELLIPSE {
                        point: vec2!(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5),
                        radiusX: r[2] * 0.5,
                        radiusY: r[3] * 0.5,
                    };
                    if let Some(fb) = &fill_brush {
                        self.target.FillEllipse(&el, fb);
                    }
                    self.target.DrawEllipse(&el, &stroke_brush, stroke_w, Some(&self.stroke_round));
                }
                DrawShape::Line => {
                    if p.points.len() >= 2 {
                        let a = vec2!(p.points[0][0] as f32 - ox, p.points[0][1] as f32 - oy);
                        let b = vec2!(p.points[1][0] as f32 - ox, p.points[1][1] as f32 - oy);
                        self.target.DrawLine(a, b, &stroke_brush, stroke_w, Some(&self.stroke_round));
                    }
                }
                DrawShape::Arrow => {
                    if p.points.len() >= 2 {
                        let a_g = p.points[0];
                        let b_g = p.points[1];
                        let a = vec2!(a_g[0] as f32 - ox, a_g[1] as f32 - oy);
                        let b = vec2!(b_g[0] as f32 - ox, b_g[1] as f32 - oy);
                        let tangent = if item.spec.straight {
                            self.target.DrawLine(a, b, &stroke_brush, stroke_w, Some(&self.stroke_round));
                            (b.X - a.X, b.Y - a.Y)
                        } else {
                            let ctrl_g = arrow_control_point(a_g, b_g);
                            let ctrl = vec2!(ctrl_g[0] as f32 - ox, ctrl_g[1] as f32 - oy);
                            if let Ok(geom) = self.d2d.CreatePathGeometry()
                                && let Ok(sink) = geom.Open()
                            {
                                sink.BeginFigure(a, D2D1_FIGURE_BEGIN_HOLLOW);
                                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                                    point1: ctrl,
                                    point2: b,
                                });
                                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                                if sink.Close().is_ok() {
                                    self.target.DrawGeometry(&geom, &stroke_brush, stroke_w, Some(&self.stroke_round));
                                }
                            }
                            (b.X - ctrl.X, b.Y - ctrl.Y)
                        };
                        self.draw_arrowhead(b.X, b.Y, tangent.0, tangent.1, stroke_w, &stroke_brush);
                    }
                }
                DrawShape::Stroke | DrawShape::Pen | DrawShape::Marker => {
                    let is_marker = item.spec.shape == DrawShape::Marker;
                    let w = if is_marker {
                        (item.spec.width.unwrap_or(14) as f32).max(8.0)
                    } else {
                        stroke_w
                    };
                    let ink_alpha = if is_marker { alpha * 0.45 } else { alpha };
                    if let Some(ib) = self.brush(item.color, ink_alpha)
                        && p.points.len() >= 2
                    {
                        for win in p.points.windows(2) {
                            let a = vec2!(win[0][0] as f32 - ox, win[0][1] as f32 - oy);
                            let b = vec2!(win[1][0] as f32 - ox, win[1][1] as f32 - oy);
                            self.target.DrawLine(a, b, &ib, w, Some(&self.stroke_round));
                        }
                    }
                }
                DrawShape::Step => {
                    let cx = p.anchor[0] as f32 - ox;
                    let cy = p.anchor[1] as f32 - oy;
                    let el = D2D1_ELLIPSE {
                        point: vec2!(cx, cy),
                        radiusX: 13.0,
                        radiusY: 13.0,
                    };
                    self.target.FillEllipse(&el, &stroke_brush);
                    if let Some(white) = self.brush([255, 255, 255, 255], alpha) {
                        let k = HSTRING::from(item.spec.step.unwrap_or(1).to_string());
                        self.target.DrawText(
                            &k,
                            &self.fmt_badge,
                            &d2d_rect(cx - 13.0, cy - 13.0, 26.0, 26.0),
                            &white,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
                DrawShape::Label | DrawShape::Text => {
                    if let Some(txt) = &item.spec.text {
                        let cx = p.anchor[0] as f32 - ox;
                        let cy = p.anchor[1] as f32 - oy;
                        self.draw_pill(txt, cx, cy, item.color, alpha);
                    }
                }
                DrawShape::Card | DrawShape::Answer => {
                    let box_g = card_box(item, screen_bounds);
                    self.draw_card(
                        box_g[0] as f32 - ox,
                        box_g[1] as f32 - oy,
                        box_g[2] as f32,
                        box_g[3] as f32,
                        item.spec.shape == DrawShape::Answer,
                        item.spec.text.as_deref().unwrap_or(""),
                        item.color,
                        alpha,
                    );
                }
                DrawShape::Erase => {}
            }

            if item.spec.shape.takes_label()
                && let Some(txt) = &item.spec.text
            {
                let lx = (p.anchor[0] as f32 - ox).clamp(16.0, self.width as f32 - 220.0);
                let ly = (p.anchor[1] as f32 - oy + 6.0).clamp(12.0, self.height as f32 - 36.0);
                self.draw_pill(txt, lx, ly, item.color, alpha);
            }
        }
    }

    unsafe fn draw_arrowhead(
        &self,
        tip_x: f32,
        tip_y: f32,
        dx: f32,
        dy: f32,
        stroke_w: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        let ux = dx / len;
        let uy = dy / len;
        let head = (10.0 + stroke_w * 1.4).min(20.0);
        let wing = head * 0.48;
        let tip = vec2!(tip_x, tip_y);
        let left = vec2!(tip_x - ux * head + (-uy) * wing, tip_y - uy * head + ux * wing);
        let right = vec2!(tip_x - ux * head - (-uy) * wing, tip_y - uy * head - ux * wing);
        unsafe {
            if let Ok(geom) = self.d2d.CreatePathGeometry()
                && let Ok(sink) = geom.Open()
            {
                sink.BeginFigure(tip, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(left);
                sink.AddLine(right);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    self.target.FillGeometry(&geom, brush, None);
                }
            }
        }
    }

    unsafe fn draw_pill(&self, text: &str, cx: f32, top_y: f32, accent: [u8; 4], alpha: f32) {
        let chars = text.chars().count().min(48) as f32;
        let w = (chars * 7.6 + 34.0).clamp(72.0, 320.0);
        let h = if text.chars().count() > 36 { 42.0 } else { 26.0 };
        let x = (cx - w * 0.5).clamp(8.0, (self.width as f32 - w - 8.0).max(8.0));
        let y = top_y.clamp(8.0, (self.height as f32 - h - 8.0).max(8.0));
        unsafe {
            let Some(bg) = self.brush([20, 22, 27, 232], alpha) else {
                return;
            };
            let Some(border) = self.brush(accent, alpha * 0.9) else {
                return;
            };
            let Some(txt_b) = self.brush([245, 247, 250, 255], alpha) else {
                return;
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: d2d_rect(x, y, w, h),
                radiusX: 12.0,
                radiusY: 12.0,
            };
            self.target.FillRoundedRectangle(&rr, &bg);
            self.target.DrawRoundedRectangle(&rr, &border, 1.5, Some(&self.stroke_round));
            // Freefall "F" badge disc
            let disc = D2D1_ELLIPSE {
                point: vec2!(x + 13.0, y + h * 0.5),
                radiusX: 7.0,
                radiusY: 7.0,
            };
            self.target.FillEllipse(&disc, &border);
            let htext = HSTRING::from(text);
            self.target.DrawText(
                &htext,
                &self.fmt_label,
                &d2d_rect(x + 25.0, y + 4.0, w - 31.0, h - 6.0),
                &txt_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_card(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        is_answer: bool,
        text: &str,
        accent: [u8; 4],
        alpha: f32,
    ) {
        unsafe {
            let Some(bg) = self.brush([24, 26, 32, 242], alpha) else {
                return;
            };
            let Some(border) = self.brush(accent, alpha * 0.85) else {
                return;
            };
            let Some(hdr_b) = self.brush([165, 175, 190, 255], alpha) else {
                return;
            };
            let Some(body_b) = self.brush([244, 246, 250, 255], alpha) else {
                return;
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: d2d_rect(x, y, w, h),
                radiusX: 12.0,
                radiusY: 12.0,
            };
            self.target.FillRoundedRectangle(&rr, &bg);
            self.target.DrawRoundedRectangle(&rr, &border, 1.5, Some(&self.stroke_round));
            let hdr = HSTRING::from(if is_answer { "Freefall Answer" } else { "Freefall Note" });
            self.target.DrawText(
                &hdr,
                &self.fmt_card_hdr,
                &d2d_rect(x + 14.0, y + 10.0, w - 28.0, 18.0),
                &hdr_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let body = HSTRING::from(text);
            self.target.DrawText(
                &body,
                &self.fmt_card_body,
                &d2d_rect(x + 14.0, y + 32.0, w - 28.0, (h - 42.0).max(20.0)),
                &body_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    unsafe fn draw_legacy_ink(
        &self,
        ink: &freefall_client_core::protocol::InkDraw,
        mapping: Option<&freefall_client_core::plan::Mapping>,
        ox: f32,
        oy: f32,
        alpha: f32,
    ) {
        let Some(m) = mapping else {
            return;
        };
        let sx = (m.region[2] / m.frame[0].max(1) as f64) as f32;
        let sy = (m.region[3] / m.frame[1].max(1) as f64) as f32;
        let gx = |k: &str| -> Option<f32> {
            ink.params
                .get(k)
                .and_then(|v| v.as_f64())
                .map(|v| m.region[0] as f32 + (v as f32) * sx - ox)
        };
        let gy = |k: &str| -> Option<f32> {
            ink.params
                .get(k)
                .and_then(|v| v.as_f64())
                .map(|v| m.region[1] as f32 + (v as f32) * sy - oy)
        };
        unsafe {
            let Some(brush) = self.brush([48, 209, 88, 240], alpha) else {
                return;
            };
            match ink.shape {
                InkShape::Circle => {
                    if let (Some(x), Some(y), Some(r)) = (gx("x"), gy("y"), ink.params.get("r").and_then(|v| v.as_f64()))
                    {
                        self.target.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: vec2!(x, y),
                                radiusX: r as f32 * sx,
                                radiusY: r as f32 * sx,
                            },
                            &brush,
                            3.0,
                            Some(&self.stroke_round),
                        );
                    }
                }
                InkShape::Rect => {
                    if let (Some(x), Some(y), Some(w), Some(h)) = (
                        gx("x"),
                        gy("y"),
                        ink.params.get("w").and_then(|v| v.as_f64()),
                        ink.params.get("h").and_then(|v| v.as_f64()),
                    ) {
                        self.target.DrawRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: d2d_rect(x, y, w as f32 * sx, h as f32 * sy),
                                radiusX: 6.0,
                                radiusY: 6.0,
                            },
                            &brush,
                            3.0,
                            Some(&self.stroke_round),
                        );
                    }
                }
                InkShape::Line | InkShape::Arrow => {
                    if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (gx("x1"), gy("y1"), gx("x2"), gy("y2")) {
                        let a = vec2!(x1, y1);
                        let b = vec2!(x2, y2);
                        self.target.DrawLine(a, b, &brush, 3.0, Some(&self.stroke_round));
                        if ink.shape == InkShape::Arrow {
                            self.draw_arrowhead(b.X, b.Y, x2 - x1, y2 - y1, 3.0, &brush);
                        }
                    }
                }
                InkShape::Text => {
                    if let (Some(x), Some(y), Some(t)) =
                        (gx("x"), gy("y"), ink.params.get("text").and_then(|v| v.as_str()))
                    {
                        self.draw_pill(t, x, y, [48, 209, 88, 240], alpha);
                    }
                }
                InkShape::Clear => {}
            }
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.dib.into());
            let _ = DeleteDC(self.mem_dc);
        }
    }
}



fn d2d_rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w.max(1.0),
        bottom: y + h.max(1.0),
    }
}

unsafe fn create_bgra_dib(dc: HDC, width: i32, height: i32) -> Result<HBITMAP, String> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    unsafe {
        CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| format!("CreateDIBSection: {e}"))
    }
}

struct WindowCtx {
    state: Arc<Mutex<OverlayState>>,
    renderer: Renderer,
    vx: i32,
    vy: i32,
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{GWLP_USERDATA, GetWindowLongPtrW, SetWindowLongPtrW};
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowCtx;
        match msg {
            WM_APP_REDRAW => {
                if !ptr.is_null() {
                    let ctx = &mut *ptr;
                    if let Ok(mut st) = ctx.state.lock() {
                        let now = st.now_s();
                        st.expire_at(now);
                        let _ = st.take_dirty();
                        ctx.renderer.paint(hwnd, ctx.vx, ctx.vy, &st);
                        if !st.is_empty() {
                            let _ = SetTimer(Some(hwnd), FADE_TIMER_ID, 33, None);
                        } else {
                            let _ = KillTimer(Some(hwnd), FADE_TIMER_ID);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == FADE_TIMER_ID => {
                if !ptr.is_null() {
                    let ctx = &mut *ptr;
                    if let Ok(mut st) = ctx.state.lock() {
                        let now = st.now_s();
                        st.expire_at(now);
                        if st.take_dirty() {
                            ctx.renderer.paint(hwnd, ctx.vx, ctx.vy, &st);
                        }
                        if st.is_empty() {
                            let _ = KillTimer(Some(hwnd), FADE_TIMER_ID);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_APP_VISIBILITY => {
                let visible = wparam.0 != 0;
                let _ = SetWindowDisplayAffinity(hwnd, if visible { WDA_NONE } else { WDA_EXCLUDEFROMCAPTURE });
                LRESULT(0)
            }
            WM_APP_QUIT => {
                let _ = KillTimer(Some(hwnd), FADE_TIMER_ID);
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                if !ptr.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(ptr));
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn run_overlay_thread(
    state: Arc<Mutex<OverlayState>>,
    visible_in_capture: bool,
    tx: mpsc::SyncSender<Result<isize, String>>,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);

        let renderer = match Renderer::new(vw, vh) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class_name: PCWSTR = w!("FreefallGuideOverlay");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let ex_style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let Ok(hwnd) = CreateWindowExW(
            ex_style,
            class_name,
            w!("Freefall Guide Overlay"),
            WS_POPUP,
            vx,
            vy,
            vw,
            vh,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            let _ = tx.send(Err("CreateWindowExW failed for Guide overlay".into()));
            return;
        };
        let _ = SetWindowDisplayAffinity(
            hwnd,
            if visible_in_capture {
                WDA_NONE
            } else {
                WDA_EXCLUDEFROMCAPTURE
            },
        );
        let ctx = Box::new(WindowCtx {
            state,
            renderer,
            vx,
            vy,
        });
        windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
            Box::into_raw(ctx) as isize,
        );
        let _ = tx.send(Ok(hwnd.0 as isize));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
