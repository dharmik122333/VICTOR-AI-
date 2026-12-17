//! Pure parser, geometry placement, color mapping, and board state for
//! Freefall's on-screen drawing / Guide mode (`x-draw` in
//! `protocol/freefall-protocol.v1.json`). Shared across native clients.

use crate::plan::Mapping;

pub const MAX_LABEL: usize = 120;
pub const MAX_TEXT: usize = 120;
pub const MAX_CARD: usize = 600;
pub const MAX_ANSWER: usize = 4000;
pub const MAX_STROKE_POINTS: usize = 48;
pub const MAX_INK_MOVES: usize = 64;
pub const MAX_STEP: i64 = 99;
pub const MAX_WIDTH: i64 = 24;
pub const MIN_SPEED: i64 = 50;
pub const MAX_SPEED: i64 = 4000;
pub const MAX_ON_SCREEN: usize = 24;
pub const MAX_KEPT: usize = 8;
pub const LIFE_S: f64 = 6.0;
pub const FADE_S: f64 = 0.8;
pub const MIN_ALPHA: u8 = 0x40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawShape {
    Box,
    Highlight,
    Circle,
    Ellipse,
    Line,
    Arrow,
    Stroke,
    Step,
    Label,
    Card,
    Text,
    Pen,
    Marker,
    Erase,
    Answer,
}

impl DrawShape {
    pub fn from_verb(v: &str) -> Option<Self> {
        let canonical = match v {
            "rect" | "rectangle" => "box",
            "oval" => "ellipse",
            "polyline" => "stroke",
            "highlighter" => "marker",
            "badge" => "step",
            "eraser" => "erase",
            "callout" => "card",
            other => other,
        };
        match canonical {
            "box" => Some(Self::Box),
            "highlight" => Some(Self::Highlight),
            "circle" => Some(Self::Circle),
            "ellipse" => Some(Self::Ellipse),
            "line" => Some(Self::Line),
            "arrow" => Some(Self::Arrow),
            "stroke" => Some(Self::Stroke),
            "step" => Some(Self::Step),
            "label" => Some(Self::Label),
            "card" => Some(Self::Card),
            "text" => Some(Self::Text),
            "pen" => Some(Self::Pen),
            "marker" => Some(Self::Marker),
            "erase" => Some(Self::Erase),
            "answer" => Some(Self::Answer),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Box => "box",
            Self::Highlight => "highlight",
            Self::Circle => "circle",
            Self::Ellipse => "ellipse",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::Stroke => "stroke",
            Self::Step => "step",
            Self::Label => "label",
            Self::Card => "card",
            Self::Text => "text",
            Self::Pen => "pen",
            Self::Marker => "marker",
            Self::Erase => "erase",
            Self::Answer => "answer",
        }
    }

    pub fn takes_element(self) -> bool {
        matches!(
            self,
            Self::Box
                | Self::Highlight
                | Self::Circle
                | Self::Ellipse
                | Self::Arrow
                | Self::Step
                | Self::Label
                | Self::Card
                | Self::Answer
        )
    }

    pub fn takes_label(self) -> bool {
        matches!(
            self,
            Self::Box | Self::Highlight | Self::Circle | Self::Ellipse | Self::Arrow | Self::Step
        )
    }

    pub fn needs_text(self) -> bool {
        matches!(self, Self::Label | Self::Card | Self::Text | Self::Answer)
    }

    pub fn takes_width(self) -> bool {
        matches!(
            self,
            Self::Line
                | Self::Arrow
                | Self::Stroke
                | Self::Pen
                | Self::Marker
                | Self::Box
                | Self::Highlight
                | Self::Circle
                | Self::Ellipse
        )
    }

    pub fn takes_icon(self) -> bool {
        matches!(self, Self::Label | Self::Card | Self::Step | Self::Answer)
    }

    pub fn paced(self) -> bool {
        matches!(self, Self::Stroke | Self::Pen | Self::Marker)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawSpec {
    pub shape: DrawShape,
    pub nums: Vec<i64>,
    pub element: Option<u32>,
    pub step: Option<u8>,
    pub text: Option<String>,
    pub id: Option<String>,
    pub color: Option<[u8; 4]>,
    pub keep: bool,
    pub icon: Option<String>,
    pub width: Option<u8>,
    pub speed: Option<u16>,
    pub straight: bool,
}

impl DrawSpec {
    pub fn new(shape: DrawShape) -> Self {
        Self {
            shape,
            nums: Vec::new(),
            element: None,
            step: None,
            text: None,
            id: None,
            color: None,
            keep: false,
            icon: None,
            width: None,
            speed: None,
            straight: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DrawCmd {
    Draw(DrawSpec),
    Clear,
}

pub fn named_color(name: &str) -> Option<[u8; 4]> {
    let [r, g, b]: [u8; 3] = match name.to_ascii_lowercase().as_str() {
        "red" => [255, 69, 58],
        "orange" => [255, 159, 10],
        "yellow" => [255, 214, 10],
        "green" => [48, 209, 88],
        "mint" => [102, 212, 207],
        "teal" => [64, 200, 224],
        "cyan" => [100, 210, 255],
        "blue" => [10, 132, 255],
        "indigo" => [94, 92, 230],
        "purple" => [191, 90, 242],
        "pink" => [255, 55, 95],
        "brown" => [172, 142, 104],
        "gray" | "grey" => [152, 152, 157],
        "white" => [255, 255, 255],
        "black" => [28, 28, 30],
        _ => return None,
    };
    Some([r, g, b, 255])
}

pub fn parse_color(raw: &str) -> Result<[u8; 4], String> {
    if let Some(c) = named_color(raw) {
        return Ok(c);
    }
    let hex = raw.strip_prefix('#').ok_or_else(|| format!("unknown color {raw}"))?;
    if (hex.len() != 6 && hex.len() != 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("bad hex color {raw}"));
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(255);
    let r = byte(0);
    let g = byte(2);
    let b = byte(4);
    let a = if hex.len() == 8 { byte(6) } else { 255 };
    if a < MIN_ALPHA {
        return Err("color alpha too faint (min 0x40)".into());
    }
    Ok([r, g, b, a])
}

pub fn default_color(shape: DrawShape) -> [u8; 4] {
    match shape {
        DrawShape::Marker => [255, 214, 10, 140],
        DrawShape::Highlight | DrawShape::Box => [10, 132, 255, 235],
        DrawShape::Arrow | DrawShape::Step => [48, 209, 88, 245],
        _ => [100, 210, 255, 240],
    }
}

fn split_tokens(rest: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ',') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '"' {
            let mut tok = String::from('"');
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                let c = chars[i];
                tok.push(c);
                i += 1;
                if c == '\\' && i < chars.len() {
                    tok.push(chars[i]);
                    i += 1;
                    continue;
                }
                if c == '"' {
                    closed = true;
                    break;
                }
            }
            if !closed {
                return Err("unterminated quoted string".into());
            }
            out.push(tok);
        } else {
            let mut tok = String::new();
            while i < chars.len() && !chars[i].is_whitespace() && chars[i] != ',' {
                tok.push(chars[i]);
                i += 1;
            }
            out.push(tok);
        }
    }
    Ok(out)
}

fn unquote(tok: &str) -> Result<String, String> {
    let inner = tok
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| "expected quoted string".to_string())?;
    let mut out = String::with_capacity(inner.len());
    let mut it = inner.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => return Err("dangling escape in string".into()),
            }
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

fn valid_id(id: &str) -> bool {
    (1..=24).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn max_text_len(shape: DrawShape) -> usize {
    match shape {
        DrawShape::Card => MAX_CARD,
        DrawShape::Answer => MAX_ANSWER,
        DrawShape::Text => MAX_TEXT,
        _ => MAX_LABEL,
    }
}

/// Parse one brain draw line (returns `Ok(None)` if not a draw verb).
pub fn parse_draw(line: &str) -> Result<Option<DrawCmd>, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let (verb_raw, rest) = match trimmed.split_once(|c: char| c.is_whitespace()) {
        Some((v, r)) => (v.to_ascii_lowercase(), r.trim()),
        None => (trimmed.to_ascii_lowercase(), ""),
    };
    if verb_raw == "clear" {
        if !rest.is_empty() {
            return Err("clear takes no arguments".into());
        }
        return Ok(Some(DrawCmd::Clear));
    }
    let verb_clean = verb_raw.strip_suffix(':').filter(|v| *v == "answer").unwrap_or(&verb_raw);
    let Some(shape) = DrawShape::from_verb(verb_clean) else {
        return Ok(None);
    };
    let mut toks = split_tokens(rest)?;
    if shape == DrawShape::Answer
        && let Some(first) = toks.first_mut()
        && let Some(stripped) = first.strip_prefix(':')
    {
        if stripped.is_empty() {
            toks.remove(0);
        } else {
            *first = stripped.to_string();
        }
    }
    if shape == DrawShape::Answer && !toks.is_empty() {
        let first = &toks[0];
        let starts = first.parse::<i64>().is_ok()
            || first.starts_with('#')
            || (first.starts_with('"') && first.ends_with('"'));
        if !starts {
            let body = rest.strip_prefix(':').unwrap_or(rest).trim();
            let quoted = format!("\"{}\"", body.replace('\\', "\\\\").replace('"', "\\\""));
            toks = vec![quoted];
        }
    }

    let mut spec = DrawSpec::new(shape);
    let mut idx = 0usize;

    if shape == DrawShape::Step {
        let k_tok = toks.get(idx).ok_or("step needs K X Y or K #N")?;
        let k: i64 = k_tok.parse().map_err(|_| "step needs K X Y or K #N".to_string())?;
        if !(1..=MAX_STEP).contains(&k) {
            return Err(format!("step number must be 1-{MAX_STEP}"));
        }
        spec.step = Some(k as u8);
        idx += 1;
    }

    if let Some(tok) = toks.get(idx)
        && let Some(el_str) = tok.strip_prefix('#')
        && !el_str.is_empty()
        && el_str.bytes().all(|b| b.is_ascii_digit())
    {
        if !shape.takes_element() {
            return Err(format!("{} takes coordinates, not #N", shape.as_str()));
        }
        let n: u32 = el_str.parse().map_err(|_| "bad #N".to_string())?;
        if !(1..=300).contains(&n) {
            return Err(format!("no element #{n} in the table"));
        }
        spec.element = Some(n);
        idx += 1;
    } else {
        while let Some(tok) = toks.get(idx) {
            let Ok(v) = tok.parse::<i64>() else {
                break;
            };
            spec.nums.push(v);
            idx += 1;
        }
    }

    if let Some(tok) = toks.get(idx)
        && tok.starts_with('"')
    {
        if !shape.takes_label() && !shape.needs_text() {
            return Err(format!("{} takes no text", shape.as_str()));
        }
        let text = unquote(tok)?;
        let limit = max_text_len(shape);
        if text.chars().count() > limit {
            return Err(format!("{} text exceeds {limit} characters", shape.as_str()));
        }
        if !text.is_empty() {
            spec.text = Some(text);
        }
        idx += 1;
    }

    for opt in &toks[idx..] {
        if let Some(id) = opt.strip_prefix('@') {
            if !valid_id(id) {
                return Err(format!("bad @id {id}"));
            }
            spec.id = Some(id.to_string());
        } else if opt == "keep" {
            if shape == DrawShape::Erase {
                return Err("erase takes no keep".into());
            }
            spec.keep = true;
        } else if opt == "straight" {
            if shape != DrawShape::Arrow {
                return Err("straight applies only to arrow".into());
            }
            spec.straight = true;
        } else if let Some(val) = opt.strip_prefix("color=") {
            if shape == DrawShape::Erase {
                return Err("erase takes no color".into());
            }
            spec.color = Some(parse_color(val)?);
        } else if let Some(val) = opt.strip_prefix("icon=") {
            if !shape.takes_icon() {
                return Err(format!("{} takes no icon", shape.as_str()));
            }
            if !val.is_empty() {
                spec.icon = Some(val.to_string());
            }
        } else if let Some(val) = opt.strip_prefix("width=") {
            if !shape.takes_width() {
                return Err(format!("{} takes no width", shape.as_str()));
            }
            let w: i64 = val.parse().map_err(|_| "width must be 1..=24".to_string())?;
            if !(1..=MAX_WIDTH).contains(&w) {
                return Err("width must be 1..=24".into());
            }
            spec.width = Some(w as u8);
        } else if let Some(val) = opt.strip_prefix("speed=") {
            if !shape.paced() {
                return Err(format!("{} takes no speed", shape.as_str()));
            }
            let s: i64 = match val {
                "slow" => 300,
                "normal" => 700,
                "fast" => 1600,
                other => other.parse().map_err(|_| "bad speed".to_string())?,
            };
            if !(MIN_SPEED..=MAX_SPEED).contains(&s) {
                return Err("speed must be 50..=4000".into());
            }
            spec.speed = Some(s as u16);
        } else if let Some(c) = named_color(opt) {
            if shape == DrawShape::Erase {
                return Err("erase takes no color".into());
            }
            spec.color = Some(c);
        } else {
            return Err(format!("unknown draw option {opt}"));
        }
    }

    if shape.needs_text() && spec.text.is_none() {
        return Err(format!("{} needs text", shape.as_str()));
    }

    if spec.element.is_none() {
        let n = spec.nums.len();
        match shape {
            DrawShape::Box | DrawShape::Highlight | DrawShape::Ellipse => {
                if n != 4 || spec.nums[2] <= 0 || spec.nums[3] <= 0 {
                    return Err(format!("{} needs X Y W H", shape.as_str()));
                }
            }
            DrawShape::Circle => {
                if n != 3 || spec.nums[2] <= 0 {
                    return Err("circle needs X Y R".into());
                }
            }
            DrawShape::Line | DrawShape::Arrow => {
                if n != 4 || (spec.nums[0] == spec.nums[2] && spec.nums[1] == spec.nums[3]) {
                    return Err(format!("{} needs X1 Y1 X2 Y2", shape.as_str()));
                }
            }
            DrawShape::Stroke => {
                if n < 4 || n % 2 != 0 || n > 2 * MAX_STROKE_POINTS {
                    return Err("stroke needs 2..=48 X Y pairs".into());
                }
            }
            DrawShape::Pen | DrawShape::Marker => {
                if n < 4 || n % 2 != 0 || n > 2 + 2 * MAX_INK_MOVES {
                    return Err("pen/marker needs X Y and 1..=64 DX DY pairs".into());
                }
            }
            DrawShape::Step | DrawShape::Label | DrawShape::Card | DrawShape::Text => {
                if n != 2 {
                    return Err(format!("{} needs X Y", shape.as_str()));
                }
            }
            DrawShape::Erase => {
                if !((n == 0 && spec.id.is_some()) || (n == 4 && spec.id.is_none() && spec.nums[2] > 0 && spec.nums[3] > 0))
                {
                    return Err("erase needs @id or X Y W H".into());
                }
            }
            DrawShape::Answer => {
                if n != 0 && n != 2 {
                    return Err("answer takes no coords or X Y".into());
                }
            }
        }
    }

    Ok(Some(DrawCmd::Draw(spec)))
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawPlacement {
    /// `[x, y, w, h]` in global screen coordinates.
    pub rect: [f64; 4],
    /// Polyline/arrow points `[x, y]`.
    pub points: Vec<[f64; 2]>,
    /// Anchor point `[x, y]` for labels/badges/cards.
    pub anchor: [f64; 2],
}

fn bounding(pts: &[[f64; 2]]) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for [x, y] in pts {
        min_x = min_x.min(*x);
        min_y = min_y.min(*y);
        max_x = max_x.max(*x);
        max_y = max_y.max(*y);
    }
    [min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0)]
}

fn arrow_to_element(el: [f64; 4], bounds: Option<[f64; 4]>) -> ([f64; 2], [f64; 2]) {
    let [ex, ey, ew, eh] = el;
    let cx = ex + ew / 2.0;
    let cy = ey + eh / 2.0;
    let len = 88.0;
    let gap = 8.0;
    if let Some([bx, _by, _bw, _bh]) = bounds
        && ex - bx >= len + gap + 20.0
    {
        return ([ex - len - gap, cy - 18.0], [ex - gap, cy]);
    }
    if let Some([bx, _by, bw, _bh]) = bounds
        && (bx + bw) - (ex + ew) >= len + gap + 20.0
    {
        return ([ex + ew + len + gap, cy - 18.0], [ex + ew + gap, cy]);
    }
    ([cx - 24.0, (ey - len - gap).max(12.0)], [cx, ey - gap])
}

/// Place a parsed draw spec into global display coordinates.
pub fn place(
    spec: &DrawSpec,
    mapping: Option<&Mapping>,
    element: Option<[f64; 4]>,
    bounds: Option<[f64; 4]>,
) -> Option<DrawPlacement> {
    if let Some(el) = element {
        let [ex, ey, ew, eh] = el;
        let cx = ex + ew / 2.0;
        let cy = ey + eh / 2.0;
        return match spec.shape {
            DrawShape::Box | DrawShape::Highlight => Some(DrawPlacement {
                rect: [ex - 4.0, ey - 4.0, ew + 8.0, eh + 8.0],
                points: Vec::new(),
                anchor: [cx, ey + eh + 4.0],
            }),
            DrawShape::Ellipse => Some(DrawPlacement {
                rect: [ex - 10.0, ey - 8.0, ew + 20.0, eh + 16.0],
                points: Vec::new(),
                anchor: [cx, ey + eh + 8.0],
            }),
            DrawShape::Circle => {
                let r = (ew * ew + eh * eh).sqrt() / 2.0 + 4.0;
                Some(DrawPlacement {
                    rect: [cx - r, cy - r, 2.0 * r, 2.0 * r],
                    points: Vec::new(),
                    anchor: [cx, cy + r],
                })
            }
            DrawShape::Arrow => {
                let (a, b) = arrow_to_element(el, bounds);
                Some(DrawPlacement {
                    rect: bounding(&[a, b]),
                    points: vec![a, b],
                    anchor: a,
                })
            }
            DrawShape::Step => {
                let ax = ex - 4.0;
                let ay = cy;
                Some(DrawPlacement {
                    rect: [ax - 13.0, ay - 13.0, 26.0, 26.0],
                    points: Vec::new(),
                    anchor: [ax, ay],
                })
            }
            DrawShape::Label => Some(DrawPlacement {
                rect: el,
                points: Vec::new(),
                anchor: [cx, ey + eh + 6.0],
            }),
            DrawShape::Card | DrawShape::Answer => Some(DrawPlacement {
                rect: el,
                points: Vec::new(),
                anchor: [ex + ew + 12.0, ey],
            }),
            _ => None,
        };
    }

    if spec.shape == DrawShape::Answer && spec.nums.is_empty() {
        let [bx, by, bw, bh] = bounds.unwrap_or([0.0, 0.0, 1280.0, 800.0]);
        let w = 380.0_f64.min(bw - 32.0).max(200.0);
        let h = 220.0_f64.min(bh - 32.0).max(100.0);
        let x = bx + (bw - w) / 2.0;
        let y = by + 48.0;
        return Some(DrawPlacement {
            rect: [x, y, w, h],
            points: Vec::new(),
            anchor: [x + w / 2.0, y],
        });
    }

    let m = mapping?;
    let sx = m.region[2] / (m.frame[0].max(1) as f64);
    let sy = m.region[3] / (m.frame[1].max(1) as f64);
    let pt = |px: i64, py: i64| -> [f64; 2] {
        [
            m.region[0] + (px as f64 + 0.5) * sx,
            m.region[1] + (py as f64 + 0.5) * sy,
        ]
    };

    let n = &spec.nums;
    match spec.shape {
        DrawShape::Box | DrawShape::Highlight | DrawShape::Ellipse | DrawShape::Erase => {
            if n.len() != 4 {
                return None;
            }
            let a = pt(n[0], n[1]);
            let w = n[2] as f64 * sx;
            let h = n[3] as f64 * sy;
            let r = [a[0] - sx / 2.0, a[1] - sy / 2.0, w, h];
            Some(DrawPlacement {
                rect: r,
                points: Vec::new(),
                anchor: [r[0] + r[2] / 2.0, r[1] + r[3]],
            })
        }
        DrawShape::Circle => {
            if n.len() != 3 {
                return None;
            }
            let c = pt(n[0], n[1]);
            let r = n[2] as f64 * sx;
            Some(DrawPlacement {
                rect: [c[0] - r, c[1] - r, 2.0 * r, 2.0 * r],
                points: Vec::new(),
                anchor: [c[0], c[1] + r],
            })
        }
        DrawShape::Line | DrawShape::Arrow => {
            if n.len() != 4 {
                return None;
            }
            let a = pt(n[0], n[1]);
            let b = pt(n[2], n[3]);
            Some(DrawPlacement {
                rect: bounding(&[a, b]),
                points: vec![a, b],
                anchor: a,
            })
        }
        DrawShape::Stroke => {
            let pts: Vec<[f64; 2]> = n.chunks_exact(2).map(|c| pt(c[0], c[1])).collect();
            let rect = bounding(&pts);
            Some(DrawPlacement {
                rect,
                anchor: [rect[0] + rect[2] / 2.0, rect[1] + rect[3]],
                points: pts,
            })
        }
        DrawShape::Pen | DrawShape::Marker => {
            if n.len() < 4 {
                return None;
            }
            let mut x = n[0];
            let mut y = n[1];
            let mut pts = vec![pt(x, y)];
            for c in n[2..].chunks_exact(2) {
                x += c[0];
                y += c[1];
                pts.push(pt(x, y));
            }
            let rect = bounding(&pts);
            Some(DrawPlacement {
                rect,
                anchor: [rect[0] + rect[2] / 2.0, rect[1] + rect[3]],
                points: pts,
            })
        }
        DrawShape::Step | DrawShape::Label | DrawShape::Card | DrawShape::Text | DrawShape::Answer => {
            if n.len() != 2 {
                return None;
            }
            let a = pt(n[0], n[1]);
            Some(DrawPlacement {
                rect: [a[0] - 13.0, a[1] - 13.0, 26.0, 26.0],
                points: Vec::new(),
                anchor: a,
            })
        }
    }
}

#[derive(Debug, Clone)]
pub struct DrawItem {
    pub uid: u64,
    pub spec: DrawSpec,
    pub placement: DrawPlacement,
    pub color: [u8; 4],
    pub created_s: f64,
    pub on_element: bool,
}

impl DrawItem {
    pub fn opacity(&self, now_s: f64) -> f32 {
        if self.spec.keep {
            return 1.0;
        }
        let age = (now_s - self.created_s).max(0.0);
        if age >= LIFE_S {
            0.0
        } else if age <= LIFE_S - FADE_S {
            1.0
        } else {
            ((LIFE_S - age) / FADE_S).clamp(0.0, 1.0) as f32
        }
    }
}

#[derive(Debug, Default)]
pub struct DrawBoard {
    next_uid: u64,
    pub paused: bool,
    pub items: Vec<DrawItem>,
}

fn rects_intersect(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] < b[0] + b[2] && a[0] + a[2] > b[0] && a[1] < b[1] + b[3] && a[1] + a[3] > b[1]
}

impl DrawBoard {
    pub fn add(
        &mut self,
        spec: DrawSpec,
        placement: DrawPlacement,
        on_element: bool,
        now_s: f64,
    ) -> Result<u64, String> {
        self.expire(now_s);
        if self.paused {
            return Err("draw_paused: the user turned drawing off".into());
        }
        if let Some(id) = &spec.id {
            self.items.retain(|it| it.spec.id.as_deref() != Some(id));
        }
        if spec.keep {
            let kept = self.items.iter().filter(|it| it.spec.keep).count();
            if kept >= MAX_KEPT {
                return Err(format!("draw_limit: at most {MAX_KEPT} kept drawings"));
            }
        }
        while self.items.len() >= MAX_ON_SCREEN {
            if let Some(pos) = self.items.iter().position(|it| !it.spec.keep) {
                self.items.remove(pos);
            } else {
                return Err(format!("draw_limit: at most {MAX_ON_SCREEN} drawings on screen"));
            }
        }
        self.next_uid += 1;
        let color = spec.color.unwrap_or_else(|| default_color(spec.shape));
        let uid = self.next_uid;
        self.items.push(DrawItem {
            uid,
            spec,
            placement,
            color,
            created_s: now_s,
            on_element,
        });
        Ok(uid)
    }

    pub fn erase_id(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|it| it.spec.id.as_deref() != Some(id));
        self.items.len() != before
    }

    pub fn erase_rect(&mut self, rect: [f64; 4]) -> usize {
        let before = self.items.len();
        self.items.retain(|it| !rects_intersect(it.placement.rect, rect));
        before - self.items.len()
    }

    pub fn clear(&mut self) -> Vec<String> {
        let ids: Vec<String> = self.items.iter().filter_map(|it| it.spec.id.clone()).collect();
        self.items.clear();
        ids
    }

    pub fn expire(&mut self, now_s: f64) -> bool {
        let before = self.items.len();
        self.items.retain(|it| it.spec.keep || now_s - it.created_s < LIFE_S);
        self.items.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shapes_aliases_and_options() {
        let Some(DrawCmd::Draw(b)) = parse_draw(r#"rect 10 20 100 50 "Click me" @target blue keep width=4"#).unwrap()
        else {
            panic!("expected box");
        };
        assert_eq!(b.shape, DrawShape::Box);
        assert_eq!(b.nums, vec![10, 20, 100, 50]);
        assert_eq!(b.text.as_deref(), Some("Click me"));
        assert_eq!(b.id.as_deref(), Some("target"));
        assert!(b.keep);
        assert_eq!(b.width, Some(4));
        assert_eq!(b.color, named_color("blue"));

        let Some(DrawCmd::Draw(step)) = parse_draw(r#"step 2 #4 "Save" green"#).unwrap() else {
            panic!("expected step");
        };
        assert_eq!(step.step, Some(2));
        assert_eq!(step.element, Some(4));
        assert_eq!(step.text.as_deref(), Some("Save"));

        let Some(DrawCmd::Draw(ans)) = parse_draw("answer: Click Save on the top right.").unwrap() else {
            panic!("expected answer");
        };
        assert_eq!(ans.shape, DrawShape::Answer);
        assert_eq!(ans.text.as_deref(), Some("Click Save on the top right."));

        assert_eq!(parse_draw("clear").unwrap(), Some(DrawCmd::Clear));
        assert_eq!(parse_draw("click 10 20").unwrap(), None);
    }

    #[test]
    fn board_enforces_kept_and_screen_limits() {
        let mut board = DrawBoard::default();
        let p = DrawPlacement {
            rect: [0.0, 0.0, 10.0, 10.0],
            points: vec![],
            anchor: [5.0, 10.0],
        };
        for i in 0..MAX_KEPT {
            let mut s = DrawSpec::new(DrawShape::Box);
            s.nums = vec![0, 0, 10, 10];
            s.keep = true;
            s.id = Some(format!("k{i}"));
            board.add(s, p.clone(), false, 1.0).unwrap();
        }
        let mut extra = DrawSpec::new(DrawShape::Box);
        extra.nums = vec![0, 0, 10, 10];
        extra.keep = true;
        assert!(board.add(extra, p.clone(), false, 1.0).unwrap_err().contains("draw_limit"));
        assert!(board.erase_id("k0"));
        assert_eq!(board.items.len(), MAX_KEPT - 1);
    }
}
