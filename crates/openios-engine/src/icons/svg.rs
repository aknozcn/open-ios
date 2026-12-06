//! SVG path data → move/line/cubic/close commands.
//!
//! Used offline by the icon converter (`examples/gen_icons.rs`) to turn
//! the upstream icon sources into the normalized commands that
//! [`super::blob`] stores. Whatever the input uses (relative or absolute commands, `H`/`V`, smooth
//! curves, quadratics, arcs), the output only has [`PathCmd::Move`],
//! [`PathCmd::Line`], [`PathCmd::Cubic`] and [`PathCmd::Close`].

/// One normalized path command, in absolute coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    /// Start a new sub-path.
    Move(f32, f32),
    /// Straight line to a point.
    Line(f32, f32),
    /// Cubic Bézier: two control points, then the end point.
    Cubic(f32, f32, f32, f32, f32, f32),
    /// Close the current sub-path.
    Close,
}

/// Why a path string could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SvgError {
    /// Byte offset in the input where parsing stopped.
    pub offset: usize,
    /// What was wrong.
    pub message: String,
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (at byte {})", self.message, self.offset)
    }
}

impl std::error::Error for SvgError {}

struct Scanner<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Scanner<'a> {
    fn err<T>(&self, message: &str) -> Result<T, SvgError> {
        Err(SvgError {
            offset: self.i,
            message: message.to_string(),
        })
    }

    /// Skips whitespace and at most one comma.
    fn skip_sep(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
        if self.i < self.s.len() && self.s[self.i] == b',' {
            self.i += 1;
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }
    }

    fn at_end(&mut self) -> bool {
        self.skip_sep();
        self.i >= self.s.len()
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn digits(&mut self) -> usize {
        let start = self.i;
        while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
            self.i += 1;
        }
        self.i - start
    }

    /// Reads one number. Handles signs, a missing leading or trailing
    /// digit (`.5`, `5.`), exponents, and packed input like `1.5.5`
    /// (two numbers) or `1-2` (two numbers).
    fn number(&mut self) -> Result<f64, SvgError> {
        self.skip_sep();
        let start = self.i;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let int_digits = self.digits();
        let mut frac_digits = 0;
        if self.peek() == Some(b'.') {
            self.i += 1;
            frac_digits = self.digits();
        }
        if int_digits + frac_digits == 0 {
            self.i = start;
            return self.err("expected a number");
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let save = self.i;
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if self.digits() == 0 {
                self.i = save;
            }
        }
        let text = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
        match text.parse::<f64>() {
            Ok(v) if v.is_finite() => Ok(v),
            _ => {
                self.i = start;
                self.err("invalid number")
            }
        }
    }

    /// Reads an arc flag: a single `0` or `1`, which may be packed
    /// against the next number (`a1 1 0 01-8 8`).
    fn flag(&mut self) -> Result<bool, SvgError> {
        self.skip_sep();
        match self.peek() {
            Some(b'0') => {
                self.i += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.i += 1;
                Ok(true)
            }
            _ => self.err("expected an arc flag (0 or 1)"),
        }
    }
}

struct Builder {
    out: Vec<PathCmd>,
    cur: (f64, f64),
    start: (f64, f64),
    /// After a close, the next drawing command re-opens at `cur`.
    need_move: bool,
}

impl Builder {
    fn ensure_move(&mut self) {
        if self.need_move {
            self.out
                .push(PathCmd::Move(self.cur.0 as f32, self.cur.1 as f32));
            self.need_move = false;
        }
    }

    fn move_to(&mut self, p: (f64, f64)) {
        self.out.push(PathCmd::Move(p.0 as f32, p.1 as f32));
        self.cur = p;
        self.start = p;
        self.need_move = false;
    }

    fn line_to(&mut self, p: (f64, f64)) {
        self.ensure_move();
        self.out.push(PathCmd::Line(p.0 as f32, p.1 as f32));
        self.cur = p;
    }

    fn cubic_to(&mut self, c1: (f64, f64), c2: (f64, f64), p: (f64, f64)) {
        self.ensure_move();
        self.out.push(PathCmd::Cubic(
            c1.0 as f32,
            c1.1 as f32,
            c2.0 as f32,
            c2.1 as f32,
            p.0 as f32,
            p.1 as f32,
        ));
        self.cur = p;
    }

    fn close(&mut self) {
        if !self.need_move {
            self.out.push(PathCmd::Close);
        }
        self.cur = self.start;
        self.need_move = true;
    }

    /// SVG elliptical arc, converted to at most one cubic per quarter turn
    /// (SVG 1.1 appendix F.6 endpoint-to-center conversion).
    #[allow(clippy::too_many_arguments)]
    fn arc_to(
        &mut self,
        rx: f64,
        ry: f64,
        x_rot_deg: f64,
        large: bool,
        sweep: bool,
        p: (f64, f64),
    ) {
        let (x1, y1) = self.cur;
        let (x2, y2) = p;
        if x1 == x2 && y1 == y2 {
            return;
        }
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        if rx == 0.0 || ry == 0.0 {
            self.line_to(p);
            return;
        }
        let phi = x_rot_deg.to_radians();
        let (sin_phi, cos_phi) = phi.sin_cos();
        let dx2 = (x1 - x2) / 2.0;
        let dy2 = (y1 - y2) / 2.0;
        let x1p = cos_phi * dx2 + sin_phi * dy2;
        let y1p = -sin_phi * dx2 + cos_phi * dy2;
        let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
        if lambda > 1.0 {
            let s = lambda.sqrt();
            rx *= s;
            ry *= s;
        }
        let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
        let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
        let mut coef = if den == 0.0 {
            0.0
        } else {
            (num / den).max(0.0).sqrt()
        };
        if large == sweep {
            coef = -coef;
        }
        let cxp = coef * rx * y1p / ry;
        let cyp = -coef * ry * x1p / rx;
        let cx = cos_phi * cxp - sin_phi * cyp + (x1 + x2) / 2.0;
        let cy = sin_phi * cxp + cos_phi * cyp + (y1 + y2) / 2.0;
        let ux = (x1p - cxp) / rx;
        let uy = (y1p - cyp) / ry;
        let vx = (-x1p - cxp) / rx;
        let vy = (-y1p - cyp) / ry;
        let theta1 = uy.atan2(ux);
        let mut dtheta = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
        if !sweep && dtheta > 0.0 {
            dtheta -= std::f64::consts::TAU;
        } else if sweep && dtheta < 0.0 {
            dtheta += std::f64::consts::TAU;
        }
        let segments = ((dtheta.abs() / std::f64::consts::FRAC_PI_2) - 1e-9)
            .ceil()
            .max(1.0) as usize;
        let delta = dtheta / segments as f64;
        let alpha = 4.0 / 3.0 * (delta / 4.0).tan();
        let point = |t: f64| {
            let (st, ct) = t.sin_cos();
            (
                cx + cos_phi * rx * ct - sin_phi * ry * st,
                cy + sin_phi * rx * ct + cos_phi * ry * st,
            )
        };
        let deriv = |t: f64| {
            let (st, ct) = t.sin_cos();
            (
                -cos_phi * rx * st - sin_phi * ry * ct,
                -sin_phi * rx * st + cos_phi * ry * ct,
            )
        };
        for k in 0..segments {
            let t1 = theta1 + delta * k as f64;
            let t2 = t1 + delta;
            let (p1, d1) = (point(t1), deriv(t1));
            let (p2, d2) = (point(t2), deriv(t2));
            let c1 = (p1.0 + alpha * d1.0, p1.1 + alpha * d1.1);
            let c2 = (p2.0 - alpha * d2.0, p2.1 - alpha * d2.1);
            // Land exactly on the requested end point.
            let end = if k + 1 == segments { p } else { p2 };
            self.cubic_to(c1, c2, end);
        }
    }
}

/// Parses SVG path data (`d="…"`) into absolute move/line/cubic/close
/// commands. Supported commands: `M m L l H h V v C c S s Q q T t A a Z z`.
pub fn parse_path_data(d: &str) -> Result<Vec<PathCmd>, SvgError> {
    let mut sc = Scanner {
        s: d.as_bytes(),
        i: 0,
    };
    let mut b = Builder {
        out: Vec::new(),
        cur: (0.0, 0.0),
        start: (0.0, 0.0),
        need_move: false,
    };
    let mut cmd: Option<u8> = None;
    // Last control point of a cubic / quadratic, for S and T reflection.
    let mut last_cubic: Option<(f64, f64)> = None;
    let mut last_quad: Option<(f64, f64)> = None;
    let mut first = true;

    while !sc.at_end() {
        let c = sc.s[sc.i];
        if c.is_ascii_alphabetic() {
            if !b"MmLlHhVvCcSsQqTtAaZz".contains(&c) {
                return sc.err("unsupported path command");
            }
            sc.i += 1;
            cmd = Some(c);
        } else {
            // Implicit repeat of the previous command.
            cmd = match cmd {
                None => return sc.err("path data must start with a command"),
                Some(b'Z' | b'z') => return sc.err("numbers after a close command"),
                Some(b'M') => Some(b'L'),
                Some(b'm') => Some(b'l'),
                other => other,
            };
        }
        let c = cmd.unwrap_or(b'M');
        if first && !matches!(c, b'M' | b'm') {
            return sc.err("path data must start with a move command");
        }
        first = false;
        let rel = c.is_ascii_lowercase();
        let (ox, oy) = if rel { b.cur } else { (0.0, 0.0) };
        let mut next_cubic = None;
        let mut next_quad = None;
        match c.to_ascii_uppercase() {
            b'M' => {
                let p = (ox + sc.number()?, oy + sc.number()?);
                b.move_to(p);
            }
            b'L' => {
                let p = (ox + sc.number()?, oy + sc.number()?);
                b.line_to(p);
            }
            b'H' => {
                let x = ox + sc.number()?;
                b.line_to((x, b.cur.1));
            }
            b'V' => {
                let y = oy + sc.number()?;
                b.line_to((b.cur.0, y));
            }
            b'C' => {
                let c1 = (ox + sc.number()?, oy + sc.number()?);
                let c2 = (ox + sc.number()?, oy + sc.number()?);
                let p = (ox + sc.number()?, oy + sc.number()?);
                b.cubic_to(c1, c2, p);
                next_cubic = Some(c2);
            }
            b'S' => {
                let c2 = (ox + sc.number()?, oy + sc.number()?);
                let p = (ox + sc.number()?, oy + sc.number()?);
                let c1 = match last_cubic {
                    Some(l) => (2.0 * b.cur.0 - l.0, 2.0 * b.cur.1 - l.1),
                    None => b.cur,
                };
                b.cubic_to(c1, c2, p);
                next_cubic = Some(c2);
            }
            b'Q' => {
                let q = (ox + sc.number()?, oy + sc.number()?);
                let p = (ox + sc.number()?, oy + sc.number()?);
                quad_to(&mut b, q, p);
                next_quad = Some(q);
            }
            b'T' => {
                let p = (ox + sc.number()?, oy + sc.number()?);
                let q = match last_quad {
                    Some(l) => (2.0 * b.cur.0 - l.0, 2.0 * b.cur.1 - l.1),
                    None => b.cur,
                };
                quad_to(&mut b, q, p);
                next_quad = Some(q);
            }
            b'A' => {
                let rx = sc.number()?;
                let ry = sc.number()?;
                let rot = sc.number()?;
                let large = sc.flag()?;
                let sweep = sc.flag()?;
                let p = (ox + sc.number()?, oy + sc.number()?);
                b.arc_to(rx, ry, rot, large, sweep, p);
            }
            _ => b.close(),
        }
        last_cubic = next_cubic;
        last_quad = next_quad;
    }
    Ok(b.out)
}

/// Quadratic → cubic degree elevation.
fn quad_to(b: &mut Builder, q: (f64, f64), p: (f64, f64)) {
    let p0 = b.cur;
    let c1 = (
        p0.0 + 2.0 / 3.0 * (q.0 - p0.0),
        p0.1 + 2.0 / 3.0 * (q.1 - p0.1),
    );
    let c2 = (p.0 + 2.0 / 3.0 * (q.0 - p.0), p.1 + 2.0 / 3.0 * (q.1 - p.1));
    b.cubic_to(c1, c2, p);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// Point on a cubic at `t`.
    fn cubic_at(p0: (f32, f32), c: [f32; 6], t: f32) -> (f32, f32) {
        let u = 1.0 - t;
        let f = |a: f32, b: f32, c: f32, d: f32| {
            u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
        };
        (f(p0.0, c[0], c[2], c[4]), f(p0.1, c[1], c[3], c[5]))
    }

    #[test]
    fn rectangle_with_relative_and_axis_commands() {
        let cmds = parse_path_data("M10 10h10v10H10z").unwrap();
        assert_eq!(
            cmds,
            vec![
                PathCmd::Move(10.0, 10.0),
                PathCmd::Line(20.0, 10.0),
                PathCmd::Line(20.0, 20.0),
                PathCmd::Line(10.0, 20.0),
                PathCmd::Close,
            ]
        );
    }

    #[test]
    fn implicit_lineto_after_move_and_repeated_commands() {
        let cmds = parse_path_data("m1 1 2 0 0 2").unwrap();
        assert_eq!(
            cmds,
            vec![
                PathCmd::Move(1.0, 1.0),
                PathCmd::Line(3.0, 1.0),
                PathCmd::Line(3.0, 3.0),
            ]
        );
    }

    #[test]
    fn packed_numbers_and_exponents() {
        // `.5.5` is two numbers, `-.5` a signed one, `1e1`/`2E+0` exponents.
        let cmds = parse_path_data("M.5.5L1e1 2E+0l-.5-.5").unwrap();
        assert_eq!(cmds[0], PathCmd::Move(0.5, 0.5));
        assert_eq!(cmds[1], PathCmd::Line(10.0, 2.0));
        assert_eq!(cmds[2], PathCmd::Line(9.5, 1.5));
        // Commas and whitespace both separate; a minus sign needs neither.
        let cmds = parse_path_data(" M 1,2 L3-4 ").unwrap();
        assert_eq!(cmds[1], PathCmd::Line(3.0, -4.0));
    }

    #[test]
    fn relative_command_after_close_starts_at_subpath_origin() {
        let cmds = parse_path_data("M10 10l5 0 0 5zm2 2l1 0").unwrap();
        // After `z` the current point is (10,10), so `m2 2` lands on (12,12).
        assert_eq!(cmds[3], PathCmd::Close);
        assert_eq!(cmds[4], PathCmd::Move(12.0, 12.0));
        assert_eq!(cmds[5], PathCmd::Line(13.0, 12.0));
    }

    #[test]
    fn drawing_after_close_reopens_at_the_start() {
        let cmds = parse_path_data("M10 10l5 0zl0 5").unwrap();
        assert_eq!(cmds[3], PathCmd::Move(10.0, 10.0));
        assert_eq!(cmds[4], PathCmd::Line(10.0, 15.0));
    }

    #[test]
    fn cubic_and_smooth_cubic_reflect_the_control_point() {
        let cmds = parse_path_data("M0 0C1 2 3 4 5 6S9 10 11 12").unwrap();
        assert_eq!(cmds[1], PathCmd::Cubic(1.0, 2.0, 3.0, 4.0, 5.0, 6.0));
        // First control point of S = 2 * (5,6) - (3,4) = (7,8).
        assert_eq!(cmds[2], PathCmd::Cubic(7.0, 8.0, 9.0, 10.0, 11.0, 12.0));
        // S without a previous cubic uses the current point.
        let cmds = parse_path_data("M2 2s1 1 3 3").unwrap();
        assert_eq!(cmds[1], PathCmd::Cubic(2.0, 2.0, 3.0, 3.0, 5.0, 5.0));
    }

    #[test]
    fn quadratic_is_elevated_to_cubic() {
        let cmds = parse_path_data("M0 0Q3 6 6 0").unwrap();
        assert_eq!(cmds[1], PathCmd::Cubic(2.0, 4.0, 4.0, 4.0, 6.0, 0.0));
    }

    #[test]
    fn smooth_quadratic_reflects_the_control_point() {
        let cmds = parse_path_data("M0 0Q3 6 6 0T12 0").unwrap();
        // Reflected control point is (9,-6): cubic controls (8,-4) and (10,-4).
        assert_eq!(cmds[2], PathCmd::Cubic(8.0, -4.0, 10.0, -4.0, 12.0, 0.0));
    }

    #[test]
    fn quarter_arc_becomes_one_circular_cubic() {
        let cmds = parse_path_data("M10 0A10 10 0 0 1 0 10").unwrap();
        assert_eq!(cmds.len(), 2);
        let PathCmd::Cubic(a, b, c, d, e, f) = cmds[1] else {
            panic!("expected a cubic, got {:?}", cmds[1]);
        };
        assert!(close(e, 0.0) && close(f, 10.0));
        // Every point of a quarter circle around the origin is 10 away.
        for t in [0.25, 0.5, 0.75] {
            let (x, y) = cubic_at((10.0, 0.0), [a, b, c, d, e, f], t);
            let r = (x * x + y * y).sqrt();
            assert!((r - 10.0).abs() < 0.02, "t={t} r={r}");
        }
        // Sweep flag 1 goes through positive x/y (clockwise in screen space).
        let (x, y) = cubic_at((10.0, 0.0), [a, b, c, d, e, f], 0.5);
        assert!(x > 0.0 && y > 0.0);
    }

    #[test]
    fn sweep_flag_picks_the_other_side() {
        let cmds = parse_path_data("M10 0A10 10 0 0 0 0 10").unwrap();
        let PathCmd::Cubic(a, b, c, d, e, f) = cmds[1] else {
            panic!("expected a cubic");
        };
        // Counter-clockwise short arc around (10,10): the middle bulges
        // towards the origin side, i.e. x and y both below 10.
        let (x, y) = cubic_at((10.0, 0.0), [a, b, c, d, e, f], 0.5);
        let r = ((x - 10.0).powi(2) + (y - 10.0).powi(2)).sqrt();
        assert!((r - 10.0).abs() < 0.02, "r={r}");
        assert!(x < 5.0 && y < 5.0);
    }

    #[test]
    fn semicircle_needs_two_cubics_and_packed_flags_parse() {
        // Flags packed against the next number: `a5 5 0 01-10 0`.
        let cmds = parse_path_data("M10 0a5 5 0 01-10 0").unwrap();
        assert_eq!(cmds.len(), 3);
        let PathCmd::Cubic(.., ex, ey) = cmds[2] else {
            panic!("expected a cubic");
        };
        assert!(close(ex, 0.0) && close(ey, 0.0));
        let PathCmd::Cubic(.., mx, my) = cmds[1] else {
            panic!("expected a cubic");
        };
        // Sweep 1 turns through positive y: the midpoint is (5,5).
        assert!(close(mx, 5.0) && close(my, 5.0), "{mx},{my}");
    }

    #[test]
    fn large_arc_flag_selects_the_long_way() {
        // Same chord, radius 5, large arc: 270 degrees, three cubics.
        let cmds = parse_path_data("M5 0A5 5 0 1 1 0 5").unwrap();
        assert_eq!(cmds.len(), 1 + 3);
        // Short arc for comparison: one cubic.
        let cmds = parse_path_data("M5 0A5 5 0 0 1 0 5").unwrap();
        assert_eq!(cmds.len(), 2);
    }

    #[test]
    fn too_small_radii_are_scaled_up_to_a_semicircle() {
        let cmds = parse_path_data("M0 0A1 1 0 0 1 10 0").unwrap();
        assert_eq!(cmds.len(), 3);
        let PathCmd::Cubic(.., mx, my) = cmds[1] else {
            panic!("expected a cubic");
        };
        // Radius became 5; sweep 1 goes from angle pi to 2*pi through (5,-5).
        assert!(close(mx, 5.0) && close(my, -5.0), "{mx},{my}");
    }

    #[test]
    fn rotated_ellipse_arc_ends_on_the_target() {
        let cmds = parse_path_data("M0 0A10 4 30 0 1 12 7").unwrap();
        let PathCmd::Cubic(.., ex, ey) = *cmds.last().unwrap() else {
            panic!("expected a cubic");
        };
        assert!(close(ex, 12.0) && close(ey, 7.0));
    }

    #[test]
    fn degenerate_arcs() {
        // Zero radius is a straight line; identical endpoints draw nothing.
        let cmds = parse_path_data("M0 0A0 5 0 0 1 4 4").unwrap();
        assert_eq!(cmds[1], PathCmd::Line(4.0, 4.0));
        let cmds = parse_path_data("M3 3A5 5 0 0 1 3 3").unwrap();
        assert_eq!(cmds.len(), 1);
    }

    #[test]
    fn errors_report_a_position() {
        for bad in [
            "L10 10",
            "M10",
            "M10 10X",
            "M1 1 z 5",
            "10 10",
            "M1 1a1 1 0 2 0 1 1",
        ] {
            assert!(parse_path_data(bad).is_err(), "{bad:?} should fail");
        }
        let e = parse_path_data("M10 10 X").unwrap_err();
        assert!(e.offset >= 6, "{e}");
    }

    #[test]
    fn empty_input_is_an_empty_path() {
        assert!(parse_path_data("  ").unwrap().is_empty());
    }
}
