//! Pure-Rust crisp vector icons replacing Segoe Fluent Icons PUA glyphs and weather symbols.
//! Coordinates live in a normalized 24×24 box centered on the requested rect.
use smooth_shapes::color::Color;
use smooth_shapes::Rect;
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

fn skia_color(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba(c.r.clamp(0.0, 1.0), c.g.clamp(0.0, 1.0), c.b.clamp(0.0, 1.0), c.a.clamp(0.0, 1.0)).unwrap_or(tiny_skia::Color::TRANSPARENT)
}

pub fn is_weather_glyph(s: &str) -> bool {
    matches!(s.trim_end_matches('\u{FE0F}'), "☀" | "🌙" | "⛅" | "☁" | "🌫" | "🌧" | "🌨" | "⛈")
}

pub fn draw_weather(pm: &mut Pixmap, glyph: &str, a: Rect, size: f32, col: Color, scale: f32) {
    let g = glyph.trim_end_matches('\u{FE0F}');
    let cx = a.cx();
    let cy = a.cy();
    let s = (size / 24.0) * scale;
    let tf = Transform::from_row(s, 0.0, 0.0, s, (cx - 12.0 * (size / 24.0)) * scale, (cy - 12.0 * (size / 24.0)) * scale);
    let mut ctx = Draw::new(pm, tf, col, 1.85);
    match g {
        "☀" => {
            ctx.circle_fill(12.0, 12.0, 4.4);
            for i in 0..8 {
                let ang = i as f32 * std::f32::consts::FRAC_PI_4;
                ctx.line(12.0 + ang.cos() * 7.2, 12.0 + ang.sin() * 7.2, 12.0 + ang.cos() * 9.8, 12.0 + ang.sin() * 9.8);
            }
        }
        "🌙" => {
            let mut pb = PathBuilder::new();
            pb.move_to(14.5, 3.5);
            pb.cubic_to(9.5, 4.0, 6.0, 8.2, 6.0, 13.0);
            pb.cubic_to(6.0, 18.0, 10.0, 21.5, 15.0, 21.5);
            pb.cubic_to(17.5, 21.5, 19.6, 20.5, 21.0, 19.0);
            pb.cubic_to(16.0, 19.5, 12.0, 16.0, 12.0, 11.2);
            pb.cubic_to(12.0, 7.8, 13.0, 5.2, 14.5, 3.5);
            pb.close();
            if let Some(p) = pb.finish() {
                ctx.stroke_path(&p);
            }
        }
        "⛅" => {
            ctx.circle_stroke(9.0, 8.8, 3.2);
            ctx.line(9.0, 3.3, 9.0, 4.6);
            ctx.line(3.5, 8.8, 4.8, 8.8);
            ctx.line(5.2, 5.0, 6.1, 5.9);
            ctx.line(12.8, 5.0, 11.9, 5.9);
            ctx.cloud(13.2, 14.6, 0.78);
        }
        "☁" => ctx.cloud(12.0, 13.4, 0.95),
        "🌫" => {
            ctx.cloud(12.0, 10.4, 0.78);
            ctx.line(5.0, 16.5, 19.0, 16.5);
            ctx.line(7.0, 19.8, 17.0, 19.8);
        }
        "🌧" => {
            ctx.cloud(12.0, 10.2, 0.85);
            ctx.line(8.2, 16.2, 7.2, 19.5);
            ctx.line(12.2, 16.2, 11.2, 20.2);
            ctx.line(16.2, 16.2, 15.2, 19.5);
        }
        "🌨" => {
            ctx.cloud(12.0, 10.2, 0.85);
            ctx.circle_fill(8.0, 17.5, 1.1);
            ctx.circle_fill(12.0, 19.5, 1.1);
            ctx.circle_fill(16.0, 17.5, 1.1);
        }
        "⛈" => {
            ctx.cloud(12.0, 9.8, 0.85);
            let mut pb = PathBuilder::new();
            pb.move_to(12.8, 14.5);
            pb.line_to(10.0, 18.6);
            pb.line_to(12.4, 18.6);
            pb.line_to(11.0, 22.0);
            if let Some(p) = pb.finish() {
                ctx.stroke_path(&p);
            }
        }
        _ => {}
    }
}

/// Draw a Segoe Fluent Icons PUA glyph as a crisp vector path centered in `a`.
pub fn draw_glyph(pm: &mut Pixmap, glyph: char, a: Rect, size: f32, col: Color, scale: f32) -> bool {
    let cx = a.cx();
    let cy = a.cy();
    let unit = size / 24.0;
    let s = unit * scale;
    let tf = Transform::from_row(s, 0.0, 0.0, s, (cx - 12.0 * unit) * scale, (cy - 12.0 * unit) * scale);
    let mut d = Draw::new(pm, tf, col, 1.85);

    match glyph {
        // SETTINGS \u{E713}
        '\u{E713}' => {
            d.circle_stroke(12.0, 12.0, 3.2);
            d.circle_stroke(12.0, 12.0, 6.4);
            for i in 0..8 {
                let ang = i as f32 * std::f32::consts::FRAC_PI_4;
                d.line(12.0 + ang.cos() * 6.5, 12.0 + ang.sin() * 6.5, 12.0 + ang.cos() * 9.1, 12.0 + ang.sin() * 9.1);
            }
        }
        // SEARCH \u{E721}
        '\u{E721}' => {
            d.circle_stroke(10.5, 10.5, 6.0);
            d.line(15.0, 15.0, 20.0, 20.0);
        }
        // WIFI \u{E701}, \u{E874}, \u{E873}, \u{E872}, \u{EB5E}
        '\u{E701}' | '\u{E874}' | '\u{E873}' | '\u{E872}' | '\u{EB5E}' => {
            let level = match glyph {
                '\u{E701}' => 3,
                '\u{E874}' => 2,
                '\u{E873}' => 1,
                _ => 0,
            };
            d.circle_fill(12.0, 18.2, 1.45);
            let arcs = [(4.2, 1), (7.6, 2), (11.0, 3)];
            for (r, req) in arcs {
                let alpha = if glyph == '\u{EB5E}' || level < req { 0.30 } else { 1.0 };
                d.with_alpha(alpha, |d| d.arc(12.0, 18.2, r, -2.356, -0.785));
            }
            if glyph == '\u{EB5E}' {
                d.line(5.0, 5.0, 19.0, 19.0);
            }
        }
        // ETHERNET \u{E839}
        '\u{E839}' => {
            d.rect_stroke(6.0, 5.0, 12.0, 9.0, 1.8);
            d.line(12.0, 14.0, 12.0, 19.0);
            d.line(6.0, 19.0, 18.0, 19.0);
            d.line(9.0, 8.5, 9.0, 11.0);
            d.line(12.0, 8.5, 12.0, 11.0);
            d.line(15.0, 8.5, 15.0, 11.0);
        }
        // OFFLINE \u{F384}
        '\u{F384}' => {
            d.circle_stroke(12.0, 12.0, 8.2);
            d.line(6.5, 17.5, 17.5, 6.5);
        }
        // BLUETOOTH \u{E702}
        '\u{E702}' => {
            d.poly(&[(7.0, 7.5), (17.0, 16.5), (12.0, 20.5), (12.0, 3.5), (17.0, 7.5), (7.0, 16.5)], false);
        }
        // VOLUME \u{E992}..\u{E995}
        '\u{E992}' | '\u{E993}' | '\u{E994}' | '\u{E995}' => {
            d.poly(&[(4.5, 9.5), (8.2, 9.5), (12.6, 5.5), (12.6, 18.5), (8.2, 14.5), (4.5, 14.5)], true);
            let n = match glyph {
                '\u{E992}' => 0,
                '\u{E993}' => 1,
                '\u{E994}' => 2,
                _ => 3,
            };
            if n >= 1 {
                d.arc(13.0, 12.0, 3.2, -0.75, 0.75);
            }
            if n >= 2 {
                d.arc(13.0, 12.0, 6.0, -0.78, 0.78);
            }
            if n >= 3 {
                d.arc(13.0, 12.0, 8.6, -0.80, 0.80);
            }
        }
        // MUTE \u{E74F}
        '\u{E74F}' => {
            d.poly(&[(4.0, 9.5), (7.8, 9.5), (12.0, 5.5), (12.0, 18.5), (7.8, 14.5), (4.0, 14.5)], true);
            d.line(15.5, 9.0, 20.5, 15.0);
            d.line(20.5, 9.0, 15.5, 15.0);
        }
        // POWER \u{E7E8}
        '\u{E7E8}' => {
            d.arc(12.0, 12.5, 7.2, -1.05, 4.19);
            d.line(12.0, 3.8, 12.0, 11.5);
        }
        // LOCK \u{E72E}
        '\u{E72E}' => {
            d.rect_stroke(6.0, 10.5, 12.0, 9.5, 2.0);
            d.arc(12.0, 10.5, 3.8, std::f32::consts::PI, 2.0 * std::f32::consts::PI);
            d.line(8.2, 10.5, 8.2, 8.5);
            d.line(15.8, 10.5, 15.8, 8.5);
            d.circle_fill(12.0, 15.2, 1.3);
        }
        // MOON \u{E708}
        '\u{E708}' => {
            let mut pb = PathBuilder::new();
            pb.move_to(14.5, 3.8);
            pb.cubic_to(9.5, 4.2, 6.0, 8.2, 6.0, 13.0);
            pb.cubic_to(6.0, 17.8, 9.8, 21.0, 14.5, 21.0);
            pb.cubic_to(17.2, 21.0, 19.4, 19.8, 20.6, 18.0);
            pb.cubic_to(15.8, 18.8, 11.6, 15.2, 11.6, 10.8);
            pb.cubic_to(11.6, 7.8, 12.8, 5.4, 14.5, 3.8);
            pb.close();
            if let Some(p) = pb.finish() {
                d.stroke_path(&p);
            }
        }
        // RESTART \u{E777} & REFRESH \u{E72C}
        '\u{E777}' | '\u{E72C}' => {
            d.arc(12.0, 12.0, 7.2, -0.9, 4.0);
            d.poly(&[(14.2, 4.0), (17.2, 6.5), (13.8, 8.2)], false);
        }
        // SIGN_OUT \u{F3B1}
        '\u{F3B1}' => {
            d.poly(&[(11.0, 4.5), (5.0, 4.5), (5.0, 19.5), (11.0, 19.5)], false);
            d.line(10.0, 12.0, 20.0, 12.0);
            d.poly(&[(16.2, 8.0), (20.2, 12.0), (16.2, 16.0)], false);
        }
        // PLAY \u{F5B0}
        '\u{F5B0}' => {
            d.fill_poly(&[(7.2, 5.2), (19.0, 12.0), (7.2, 18.8)]);
        }
        // PAUSE \u{F8AE}
        '\u{F8AE}' => {
            d.rect_fill(6.8, 5.2, 3.8, 13.6, 1.2);
            d.rect_fill(13.4, 5.2, 3.8, 13.6, 1.2);
        }
        // NEXT \u{F8AD}
        '\u{F8AD}' => {
            d.fill_poly(&[(5.8, 6.0), (14.8, 12.0), (5.8, 18.0)]);
            d.rect_fill(16.2, 6.0, 2.4, 12.0, 1.0);
        }
        // PREV \u{F8AC}
        '\u{F8AC}' => {
            d.rect_fill(5.4, 6.0, 2.4, 12.0, 1.0);
            d.fill_poly(&[(18.2, 6.0), (9.2, 12.0), (18.2, 18.0)]);
        }
        // BELL \u{EA8F}
        '\u{EA8F}' => {
            d.arc(12.0, 10.0, 5.2, std::f32::consts::PI, 2.0 * std::f32::consts::PI);
            d.line(6.8, 10.0, 6.8, 14.8);
            d.line(17.2, 10.0, 17.2, 14.8);
            d.line(4.5, 16.8, 19.5, 16.8);
            d.line(6.8, 14.8, 4.5, 16.8);
            d.line(17.2, 14.8, 19.5, 16.8);
            d.arc(12.0, 18.2, 2.1, 0.0, std::f32::consts::PI);
        }
        // CALENDAR \u{E787}
        '\u{E787}' => {
            d.rect_stroke(4.5, 6.0, 15.0, 14.0, 2.0);
            d.line(4.5, 10.5, 19.5, 10.5);
            d.line(8.5, 3.8, 8.5, 7.2);
            d.line(15.5, 3.8, 15.5, 7.2);
            d.circle_fill(8.5, 14.2, 1.0);
            d.circle_fill(12.0, 14.2, 1.0);
            d.circle_fill(15.5, 14.2, 1.0);
        }
        // ADD \u{E710}
        '\u{E710}' => {
            d.line(12.0, 5.0, 12.0, 19.0);
            d.line(5.0, 12.0, 19.0, 12.0);
        }
        // DOWNLOAD \u{E896}
        '\u{E896}' => {
            d.line(12.0, 4.2, 12.0, 15.2);
            d.poly(&[(7.5, 11.2), (12.0, 15.7), (16.5, 11.2)], false);
            d.poly(&[(4.8, 16.5), (4.8, 19.5), (19.2, 19.5), (19.2, 16.5)], false);
        }
        // DELETE \u{E74D}
        '\u{E74D}' => {
            d.line(5.0, 6.8, 19.0, 6.8);
            d.line(9.5, 6.8, 9.5, 4.5);
            d.line(9.5, 4.5, 14.5, 4.5);
            d.line(14.5, 4.5, 14.5, 6.8);
            d.poly(&[(6.8, 6.8), (7.6, 19.5), (16.4, 19.5), (17.2, 6.8)], false);
            d.line(10.3, 10.5, 10.5, 16.0);
            d.line(13.7, 10.5, 13.5, 16.0);
        }
        // PIN \u{E718}
        '\u{E718}' => {
            d.line(12.0, 14.5, 12.0, 20.5);
            d.poly(&[(7.5, 14.5), (16.5, 14.5), (14.8, 10.0), (15.5, 5.2), (8.5, 5.2), (9.2, 10.0)], true);
        }
        // UNPIN \u{E77A}
        '\u{E77A}' => {
            d.line(12.0, 14.5, 12.0, 20.0);
            d.poly(&[(7.8, 14.5), (16.2, 14.5), (14.6, 10.0), (15.2, 5.5), (8.8, 5.5), (9.4, 10.0)], true);
            d.line(4.5, 4.5, 19.5, 19.5);
        }
        // CLOSE \u{E711}
        '\u{E711}' => {
            d.line(6.2, 6.2, 17.8, 17.8);
            d.line(17.8, 6.2, 6.2, 17.8);
        }
        // CHECK \u{E73E}
        '\u{E73E}' => {
            d.poly(&[(4.8, 12.8), (9.6, 17.6), (19.2, 7.0)], false);
        }
        // ARROWS
        '\u{E76C}' => d.poly(&[(9.2, 5.5), (15.8, 12.0), (9.2, 18.5)], false),
        '\u{E76B}' => d.poly(&[(14.8, 5.5), (8.2, 12.0), (14.8, 18.5)], false),
        '\u{E70D}' => d.poly(&[(5.5, 9.2), (12.0, 15.8), (18.5, 9.2)], false),
        '\u{E70E}' => d.poly(&[(5.5, 14.8), (12.0, 8.2), (18.5, 14.8)], false),
        '\u{E72B}' => {
            d.line(5.2, 12.0, 19.2, 12.0);
            d.poly(&[(10.8, 6.2), (5.0, 12.0), (10.8, 17.8)], false);
        }
        // FOLDER \u{E8B7}
        '\u{E8B7}' => {
            d.poly(&[(4.0, 6.0), (9.8, 6.0), (11.8, 8.5), (20.0, 8.5), (20.0, 18.8), (4.0, 18.8)], true);
        }
        // FILE \u{E8A5}
        '\u{E8A5}' => {
            d.poly(&[(6.0, 3.8), (14.2, 3.8), (18.2, 7.8), (18.2, 20.2), (6.0, 20.2)], true);
            d.poly(&[(14.0, 3.8), (14.0, 8.0), (18.2, 8.0)], false);
        }
        // GLOBE \u{E774}
        '\u{E774}' => {
            d.circle_stroke(12.0, 12.0, 8.2);
            d.line(3.8, 12.0, 20.2, 12.0);
            d.ellipse_stroke(12.0, 12.0, 3.8, 8.2);
        }
        // CALC \u{E8EF}
        '\u{E8EF}' => {
            d.rect_stroke(5.5, 3.8, 13.0, 16.4, 2.0);
            d.rect_stroke(8.2, 6.2, 7.6, 3.4, 0.8);
            for y in [12.8, 16.5] {
                for x in [9.0, 12.0, 15.0] {
                    d.circle_fill(x, y, 0.9);
                }
            }
        }
        // COPY \u{E8C8}
        '\u{E8C8}' => {
            d.rect_stroke(8.8, 8.2, 10.2, 12.0, 1.6);
            d.poly(&[(15.0, 8.2), (15.0, 4.2), (5.0, 4.2), (5.0, 16.2), (8.8, 16.2)], false);
        }
        // PASTE \u{E77F}
        '\u{E77F}' => {
            d.rect_stroke(5.5, 5.5, 13.0, 14.8, 1.8);
            d.rect_fill(8.8, 3.8, 6.4, 3.4, 1.0);
            d.line(8.8, 11.2, 15.2, 11.2);
            d.line(8.8, 14.8, 13.4, 14.8);
        }
        // CAMERA \u{E722}
        '\u{E722}' => {
            d.poly(&[(4.0, 8.0), (8.0, 8.0), (9.5, 5.5), (14.5, 5.5), (16.0, 8.0), (20.0, 8.0), (20.0, 18.8), (4.0, 18.8)], true);
            d.circle_stroke(12.0, 13.2, 3.2);
        }
        // MIC \u{E720}
        '\u{E720}' => {
            d.rect_stroke(9.0, 3.8, 6.0, 10.2, 3.0);
            d.arc(12.0, 12.2, 5.8, 0.0, std::f32::consts::PI);
            d.line(12.0, 18.0, 12.0, 20.8);
            d.line(8.8, 20.8, 15.2, 20.8);
        }
        // SUN \u{E706}
        '\u{E706}' => {
            d.circle_stroke(12.0, 12.0, 4.2);
            for i in 0..8 {
                let ang = i as f32 * std::f32::consts::FRAC_PI_4;
                d.line(12.0 + ang.cos() * 6.8, 12.0 + ang.sin() * 6.8, 12.0 + ang.cos() * 9.5, 12.0 + ang.sin() * 9.5);
            }
        }
        // NIGHT \u{F08C}
        '\u{F08C}' => {
            d.arc(12.0, 14.5, 4.5, std::f32::consts::PI, 2.0 * std::f32::consts::PI);
            d.line(3.8, 16.2, 20.2, 16.2);
            d.line(12.0, 5.5, 12.0, 8.0);
            d.line(6.2, 8.2, 7.8, 9.8);
            d.line(17.8, 8.2, 16.2, 9.8);
        }
        // TIMER \u{E916}
        '\u{E916}' => {
            d.circle_stroke(12.0, 13.0, 7.2);
            d.line(9.5, 3.8, 14.5, 3.8);
            d.line(12.0, 3.8, 12.0, 5.8);
            d.line(12.0, 13.0, 12.0, 8.8);
            d.line(12.0, 13.0, 15.2, 14.5);
        }
        // CLOCK \u{E823}
        '\u{E823}' => {
            d.circle_stroke(12.0, 12.0, 8.2);
            d.line(12.0, 7.2, 12.0, 12.0);
            d.line(12.0, 12.0, 15.8, 14.0);
        }
        // CPU \u{E950}
        '\u{E950}' => {
            d.rect_stroke(6.8, 6.8, 10.4, 10.4, 1.5);
            d.rect_stroke(9.6, 9.6, 4.8, 4.8, 0.8);
            for p in [9.5, 12.0, 14.5] {
                d.line(p, 3.8, p, 6.8);
                d.line(p, 17.2, p, 20.2);
                d.line(3.8, p, 6.8, p);
                d.line(17.2, p, 20.2, p);
            }
        }
        // MEMORY \u{EEA0}
        '\u{EEA0}' => {
            d.rect_stroke(3.8, 7.2, 16.4, 9.2, 1.5);
            for x in [7.2, 10.8, 14.4] {
                d.rect_fill(x, 9.8, 2.2, 3.8, 0.5);
            }
            for x in [6.5, 10.0, 14.0, 17.5] {
                d.line(x, 16.4, x, 19.0);
            }
        }
        // DISK \u{EDA2}
        '\u{EDA2}' => {
            d.rect_stroke(4.8, 6.0, 14.4, 12.0, 2.0);
            d.line(4.8, 13.8, 19.2, 13.8);
            d.circle_fill(16.0, 16.0, 1.0);
        }
        // NETWORK \u{E968}
        '\u{E968}' => {
            d.circle_stroke(12.0, 12.0, 2.6);
            d.circle_stroke(5.8, 6.2, 2.0);
            d.circle_stroke(18.2, 6.2, 2.0);
            d.circle_stroke(12.0, 19.2, 2.0);
            d.line(7.4, 7.7, 10.1, 10.2);
            d.line(16.6, 7.7, 13.9, 10.2);
            d.line(12.0, 14.6, 12.0, 17.2);
        }
        // HEADPHONES \u{E7F6}
        '\u{E7F6}' => {
            d.arc(12.0, 12.2, 7.2, std::f32::consts::PI, 2.0 * std::f32::consts::PI);
            d.rect_stroke(4.5, 12.2, 3.4, 6.2, 1.4);
            d.rect_stroke(16.1, 12.2, 3.4, 6.2, 1.4);
        }
        // SPEAKER \u{E7F5}
        '\u{E7F5}' => {
            d.rect_stroke(6.2, 4.0, 11.6, 16.0, 2.0);
            d.circle_stroke(12.0, 14.2, 3.2);
            d.circle_fill(12.0, 7.8, 1.3);
        }
        // KEYBOARD \u{E765}
        '\u{E765}' => {
            d.rect_stroke(3.8, 6.5, 16.4, 11.0, 1.8);
            for x in [7.2, 10.4, 13.6, 16.8] {
                d.circle_fill(x, 10.2, 0.85);
            }
            d.line(7.2, 14.0, 16.8, 14.0);
        }
        // PERSON \u{E77B}
        '\u{E77B}' => {
            d.circle_stroke(12.0, 8.2, 3.6);
            d.arc(12.0, 20.0, 6.8, std::f32::consts::PI * 1.08, std::f32::consts::PI * 1.92);
        }
        // BRUSH \u{E771}
        '\u{E771}' => {
            d.line(18.5, 5.5, 10.5, 13.5);
            d.poly(&[(10.5, 13.5), (7.5, 13.8), (5.5, 18.5), (10.2, 16.5)], true);
        }
        // APPS \u{E71D}
        '\u{E71D}' => {
            for y in [5.5, 13.2] {
                for x in [5.5, 13.2] {
                    d.rect_stroke(x, y, 5.3, 5.3, 1.2);
                }
            }
        }
        // INFO \u{E946}
        '\u{E946}' => {
            d.circle_stroke(12.0, 12.0, 8.2);
            d.circle_fill(12.0, 8.2, 1.05);
            d.line(12.0, 11.2, 12.0, 16.5);
        }
        // LINK \u{E71B}
        '\u{E71B}' => {
            d.rect_stroke(4.0, 9.2, 8.5, 5.6, 2.8);
            d.rect_stroke(11.5, 9.2, 8.5, 5.6, 2.8);
        }
        // SHIELD \u{EA18}
        '\u{EA18}' => {
            d.poly(&[(12.0, 3.8), (19.0, 6.8), (18.2, 13.8), (12.0, 20.2), (5.8, 13.8), (5.0, 6.8)], true);
        }
        // PICTURE \u{E8B9}
        '\u{E8B9}' => {
            d.rect_stroke(4.2, 5.5, 15.6, 13.0, 1.8);
            d.circle_fill(8.5, 9.6, 1.3);
            d.poly(&[(4.5, 16.8), (9.8, 11.8), (13.6, 15.2), (16.4, 12.6), (19.6, 16.8)], false);
        }
        // TEXT \u{E8D2}
        '\u{E8D2}' => {
            d.line(5.5, 6.2, 18.5, 6.2);
            d.line(12.0, 6.2, 12.0, 18.5);
            d.line(8.8, 18.5, 15.2, 18.5);
        }
        // MORE \u{E712}
        '\u{E712}' => {
            for x in [6.5, 12.0, 17.5] {
                d.circle_fill(x, 12.0, 1.5);
            }
        }
        // LEAF \u{EC0A}
        '\u{EC0A}' => {
            let mut pb = PathBuilder::new();
            pb.move_to(5.5, 18.5);
            pb.cubic_to(5.5, 9.0, 11.0, 4.8, 19.2, 4.8);
            pb.cubic_to(19.2, 13.0, 15.0, 18.5, 5.5, 18.5);
            pb.close();
            if let Some(p) = pb.finish() {
                d.stroke_path(&p);
            }
            d.line(5.5, 18.5, 13.8, 10.2);
        }
        // SPEED \u{EC4A}
        '\u{EC4A}' => {
            d.arc(12.0, 15.0, 7.6, std::f32::consts::PI, 2.0 * std::f32::consts::PI);
            d.line(12.0, 15.0, 16.5, 10.2);
            d.circle_fill(12.0, 15.0, 1.4);
        }
        // CODE \u{E943}
        '\u{E943}' => {
            d.poly(&[(8.8, 7.5), (4.2, 12.0), (8.8, 16.5)], false);
            d.poly(&[(15.2, 7.5), (19.8, 12.0), (15.2, 16.5)], false);
            d.line(13.2, 5.5, 10.8, 18.5);
        }
        // HOME \u{E80F}
        '\u{E80F}' => {
            d.poly(&[(4.2, 11.2), (12.0, 4.5), (19.8, 11.2)], false);
            d.poly(&[(6.5, 10.0), (6.5, 19.2), (17.5, 19.2), (17.5, 10.0)], false);
        }
        // HIDE \u{ED1A}
        '\u{ED1A}' => {
            d.arc(12.0, 16.0, 8.2, -2.55, -0.59);
            d.arc(12.0, 8.0, 8.2, 0.59, 2.55);
            d.circle_stroke(12.0, 12.0, 2.4);
            d.line(5.0, 5.0, 19.0, 19.0);
        }
        // WINDOW \u{E8A7}
        '\u{E8A7}' => {
            d.rect_stroke(4.5, 5.2, 15.0, 13.6, 1.8);
            d.line(4.5, 9.2, 19.5, 9.2);
        }
        // FOCUS \u{F272}
        '\u{F272}' => {
            d.circle_stroke(12.0, 12.0, 7.2);
            d.circle_stroke(12.0, 12.0, 3.0);
            d.circle_fill(12.0, 12.0, 1.0);
        }
        // TODO \u{E9D5}
        '\u{E9D5}' => {
            d.poly(&[(4.5, 8.2), (6.5, 10.0), (9.5, 6.2)], false);
            d.line(12.2, 8.2, 19.2, 8.2);
            d.poly(&[(4.5, 15.8), (6.5, 17.6), (9.5, 13.8)], false);
            d.line(12.2, 15.8, 19.2, 15.8);
        }
        // STASH \u{F0E3}
        '\u{F0E3}' => {
            d.rect_stroke(4.8, 7.0, 14.4, 12.2, 2.0);
            d.line(4.8, 11.2, 19.2, 11.2);
            d.line(9.5, 14.5, 14.5, 14.5);
        }
        // BOLT \u{E945}
        '\u{E945}' => {
            d.fill_poly(&[(13.5, 3.2), (6.0, 13.2), (11.5, 13.2), (10.5, 20.8), (18.0, 10.8), (12.5, 10.8)]);
        }
        // SCREEN \u{E7F4}
        '\u{E7F4}' => {
            d.rect_stroke(3.8, 5.2, 16.4, 11.0, 1.6);
            d.line(12.0, 16.2, 12.0, 19.2);
            d.line(8.2, 19.2, 15.8, 19.2);
        }
        // PLACE \u{E707}
        '\u{E707}' => {
            d.circle_stroke(12.0, 9.6, 5.2);
            d.poly(&[(7.6, 12.4), (12.0, 20.2), (16.4, 12.4)], false);
            d.circle_fill(12.0, 9.6, 1.7);
        }
        // CAST \u{EC15}
        '\u{EC15}' => {
            d.poly(&[(4.2, 8.8), (4.2, 5.2), (19.8, 5.2), (19.8, 18.8), (13.0, 18.8)], false);
            d.circle_fill(5.0, 18.2, 1.1);
            d.arc(5.0, 18.2, 4.0, -1.57, 0.0);
            d.arc(5.0, 18.2, 7.0, -1.57, 0.0);
        }
        // PICKER \u{EF3C}
        '\u{EF3C}' => {
            d.line(6.2, 17.8, 14.5, 9.5);
            d.line(12.2, 7.2, 16.8, 11.8);
            d.line(14.8, 9.2, 18.2, 5.8);
            d.line(5.2, 18.8, 7.2, 16.8);
        }
        // ACCESS \u{E776}
        '\u{E776}' => {
            d.circle_stroke(12.0, 6.2, 2.0);
            d.line(5.8, 10.2, 18.2, 10.2);
            d.line(12.0, 10.2, 12.0, 14.5);
            d.line(12.0, 14.5, 8.2, 20.0);
            d.line(12.0, 14.5, 15.8, 20.0);
        }
        // EDIT \u{E70F}
        '\u{E70F}' => {
            d.poly(&[(15.5, 4.8), (19.2, 8.5), (9.0, 18.8), (4.8, 19.2), (5.2, 15.0)], true);
        }
        // KEY \u{E8D7}
        '\u{E8D7}' => {
            d.circle_stroke(8.0, 14.0, 4.0);
            d.line(11.0, 11.0, 19.2, 5.0);
            d.line(16.2, 7.2, 18.2, 9.8);
            d.line(13.8, 9.0, 15.8, 11.6);
        }
        // STOP \u{E71A}
        '\u{E71A}' => {
            d.rect_fill(6.2, 6.2, 11.6, 11.6, 2.0);
        }
        // NOTE \u{E70B}
        '\u{E70B}' => {
            d.rect_stroke(4.8, 3.6, 14.4, 16.8, 2.2);
            d.line(8.2, 8.6, 15.8, 8.6);
            d.line(8.2, 12.2, 15.8, 12.2);
            d.line(8.2, 15.8, 13.0, 15.8);
        }
        // GPU \u{E964}
        '\u{E964}' => {
            d.rect_stroke(4.2, 6.4, 15.6, 11.2, 2.2);
            d.circle_stroke(9.6, 12.0, 3.0);
            d.circle_fill(9.6, 12.0, 1.0);
            d.line(14.8, 9.5, 16.8, 9.5);
            d.line(14.8, 12.0, 16.8, 12.0);
            d.line(14.8, 14.5, 16.8, 14.5);
            d.line(8.0, 17.6, 8.0, 20.0);
            d.line(12.0, 17.6, 12.0, 20.0);
            d.line(16.0, 17.6, 16.0, 20.0);
        }
        // CHECKBOX \u{E73A}
        '\u{E73A}' => {
            d.rect_stroke(4.8, 4.8, 14.4, 14.4, 2.8);
            d.poly(&[(8.0, 12.2), (10.8, 15.0), (16.2, 9.2)], false);
        }
        // BATTERY \u{E850}..\u{E859}, \u{E83F}
        c if ('\u{E850}'..='\u{E859}').contains(&c) || c == '\u{E83F}' => {
            let pct = if c == '\u{E83F}' { 1.0 } else { (c as u32 - 0xE850 + 1) as f32 / 10.0 };
            d.rect_stroke(3.2, 7.0, 15.6, 10.0, 1.8);
            d.rect_fill(19.6, 10.0, 1.6, 4.0, 0.7);
            let fw = (11.6 * pct).max(1.2);
            d.rect_fill(5.2, 9.0, fw, 6.0, 1.0);
        }
        // CHARGING \u{E85A}..\u{E862}, \u{E83E}, \u{EA93}
        c if ('\u{E85A}'..='\u{E862}').contains(&c) || c == '\u{E83E}' || c == '\u{EA93}' => {
            let pct = match c {
                '\u{E83E}' => 0.9,
                '\u{EA93}' => 1.0,
                _ => (c as u32 - 0xE85A + 1) as f32 / 10.0,
            };
            d.rect_stroke(3.2, 7.0, 15.6, 10.0, 1.8);
            d.rect_fill(19.6, 10.0, 1.6, 4.0, 0.7);
            let fw = (11.6 * pct).max(1.2);
            d.rect_fill(5.2, 9.0, fw, 6.0, 1.0);
            d.fill_poly(&[(11.8, 3.8), (8.2, 12.2), (11.2, 12.2), (10.2, 20.0), (14.4, 11.4), (11.4, 11.4)]);
        }
        // SAVER BATTERY \u{E863}..\u{E86B}, \u{EA94}, \u{EA95}
        c if ('\u{E863}'..='\u{E86B}').contains(&c) || c == '\u{EA94}' || c == '\u{EA95}' => {
            let pct = match c {
                '\u{EA94}' => 0.9,
                '\u{EA95}' => 1.0,
                _ => (c as u32 - 0xE863 + 1) as f32 / 10.0,
            };
            d.rect_stroke(3.2, 7.0, 15.6, 10.0, 1.8);
            d.rect_fill(19.6, 10.0, 1.6, 4.0, 0.7);
            let fw = (11.6 * pct).max(1.2);
            d.rect_fill(5.2, 9.0, fw, 6.0, 1.0);
            // Tiny leaf accent at lower-left
            d.circle_fill(6.2, 16.8, 2.1);
        }
        // VPN \u{E705}
        '\u{E705}' => {
            d.poly(&[(12.0, 3.6), (18.8, 6.4), (18.8, 12.0), (12.0, 20.2), (5.2, 12.0), (5.2, 6.4)], true);
            d.rect_fill(10.0, 10.6, 4.0, 3.6, 0.8);
            d.arc(12.0, 10.6, 1.6, std::f32::consts::PI, std::f32::consts::TAU);
        }
        // AIRPLANE \u{E709}
        '\u{E709}' => {
            d.line(4.5, 19.5, 19.5, 4.5);
            d.poly(&[(9.0, 9.0), (19.2, 10.2), (16.5, 12.8), (11.2, 12.8)], false);
            d.poly(&[(15.0, 15.0), (13.8, 4.8), (11.2, 7.5), (11.2, 12.8)], false);
        }
        // CONTRAST \u{E793}
        '\u{E793}' => {
            d.circle_stroke(12.0, 12.0, 7.6);
            d.fill_poly(&[(12.0, 4.6), (15.8, 5.8), (18.5, 8.8), (19.4, 12.0), (18.5, 15.2), (15.8, 18.2), (12.0, 19.4)]);
        }
        // SEE (eye) \u{E7B3}
        '\u{E7B3}' => {
            d.ellipse_stroke(12.0, 12.0, 8.4, 5.2);
            d.circle_fill(12.0, 12.0, 2.4);
        }
        // TASK_VIEW \u{E7C4}
        '\u{E7C4}' => {
            d.rect_stroke(3.6, 5.2, 10.4, 8.2, 1.6);
            d.rect_stroke(10.0, 10.6, 10.4, 8.2, 1.6);
        }
        // GAMEPAD \u{E7FC}
        '\u{E7FC}' => {
            d.rect_stroke(3.6, 7.4, 16.8, 9.2, 4.4);
            d.line(8.2, 10.2, 8.2, 13.8);
            d.line(6.4, 12.0, 10.0, 12.0);
            d.circle_fill(15.2, 10.8, 1.0);
            d.circle_fill(17.0, 13.0, 1.0);
        }
        // HOTSPOT \u{E88A}
        '\u{E88A}' => {
            d.circle_fill(12.0, 12.0, 1.8);
            d.arc(12.0, 12.0, 4.8, -0.75, 0.75);
            d.arc(12.0, 12.0, 4.8, std::f32::consts::PI - 0.75, std::f32::consts::PI + 0.75);
            d.arc(12.0, 12.0, 8.2, -0.85, 0.85);
            d.arc(12.0, 12.0, 8.2, std::f32::consts::PI - 0.85, std::f32::consts::PI + 0.85);
        }
        // USB \u{E88E}
        '\u{E88E}' => {
            d.line(12.0, 4.5, 12.0, 19.5);
            d.poly(&[(9.8, 7.0), (12.0, 4.2), (14.2, 7.0)], false);
            d.circle_fill(12.0, 18.8, 1.8);
            d.poly(&[(12.0, 14.5), (7.6, 11.4), (7.6, 9.2)], false);
            d.circle_fill(7.6, 8.8, 1.3);
            d.poly(&[(12.0, 12.5), (16.4, 10.0), (16.4, 8.2)], false);
            d.rect_fill(15.3, 6.8, 2.2, 2.2, 0.4);
        }
        // PHONE \u{E8EA}
        '\u{E8EA}' => {
            d.rect_stroke(6.8, 3.6, 10.4, 16.8, 2.2);
            d.line(10.4, 17.6, 13.6, 17.6);
        }
        // BAR \u{E90E}
        '\u{E90E}' => {
            d.rect_stroke(3.6, 5.0, 16.8, 14.0, 2.2);
            d.line(6.2, 15.6, 17.8, 15.6);
        }
        // HIBERNATE \u{E917}
        '\u{E917}' => {
            d.circle_stroke(12.0, 12.0, 7.4);
            d.line(12.0, 7.8, 12.0, 12.0);
            d.line(12.0, 12.0, 15.4, 14.0);
        }
        // MOUSE \u{E962}
        '\u{E962}' => {
            d.rect_stroke(6.6, 3.8, 10.8, 16.4, 5.2);
            d.line(12.0, 7.2, 12.0, 10.6);
        }
        // SLIDERS \u{E9E9}
        '\u{E9E9}' => {
            d.line(4.5, 7.2, 19.5, 7.2);
            d.circle_fill(9.0, 7.2, 2.0);
            d.line(4.5, 12.0, 19.5, 12.0);
            d.circle_fill(15.2, 12.0, 2.0);
            d.line(4.5, 16.8, 19.5, 16.8);
            d.circle_fill(10.5, 16.8, 2.0);
        }
        // MIC_OFF \u{EC54}
        '\u{EC54}' => {
            d.rect_stroke(9.2, 4.2, 5.6, 9.2, 2.8);
            d.arc(12.0, 11.6, 5.8, 0.25, std::f32::consts::PI - 0.25);
            d.line(12.0, 17.4, 12.0, 20.2);
            d.line(4.5, 4.5, 19.5, 19.5);
        }
        // QR \u{ED14}
        '\u{ED14}' => {
            d.rect_stroke(4.2, 4.2, 6.2, 6.2, 0.8);
            d.rect_stroke(13.6, 4.2, 6.2, 6.2, 0.8);
            d.rect_stroke(4.2, 13.6, 6.2, 6.2, 0.8);
            d.rect_fill(14.0, 14.0, 2.4, 2.4, 0.4);
            d.rect_fill(17.4, 17.4, 2.4, 2.4, 0.4);
            d.rect_fill(17.4, 14.0, 2.4, 2.0, 0.4);
            d.rect_fill(14.0, 17.4, 2.0, 2.4, 0.4);
        }
        // ISLANDS \u{F246}
        '\u{F246}' => {
            d.rect_stroke(3.6, 9.0, 6.6, 6.0, 3.0);
            d.rect_stroke(12.2, 9.0, 8.2, 6.0, 3.0);
        }
        _ => return false,
    }
    true
}

struct Draw<'a> {
    pm: &'a mut Pixmap,
    tf: Transform,
    col: Color,
    width: f32,
}

impl<'a> Draw<'a> {
    fn new(pm: &'a mut Pixmap, tf: Transform, col: Color, width: f32) -> Self {
        Self { pm, tf, col, width }
    }
    fn with_alpha(&mut self, alpha: f32, f: impl FnOnce(&mut Self)) {
        let old = self.col;
        self.col = old.alpha(old.a * alpha);
        f(self);
        self.col = old;
    }
    fn paint(&self) -> Paint<'static> {
        let mut p = Paint::default();
        p.set_color(skia_color(self.col));
        p.anti_alias = true;
        p
    }
    fn stroke(&self) -> Stroke {
        Stroke { width: self.width, line_cap: LineCap::Round, line_join: LineJoin::Round, miter_limit: 2.0, ..Default::default() }
    }
    fn stroke_path(&mut self, path: &tiny_skia::Path) {
        self.pm.stroke_path(path, &self.paint(), &self.stroke(), self.tf, None);
    }
    fn fill_path(&mut self, path: &tiny_skia::Path) {
        self.pm.fill_path(path, &self.paint(), tiny_skia::FillRule::Winding, self.tf, None);
    }
    fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32) {
        let mut pb = PathBuilder::new();
        pb.move_to(x1, y1);
        pb.line_to(x2, y2);
        if let Some(p) = pb.finish() {
            self.stroke_path(&p);
        }
    }
    fn poly(&mut self, pts: &[(f32, f32)], close: bool) {
        if pts.is_empty() {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            pb.line_to(x, y);
        }
        if close {
            pb.close();
        }
        if let Some(p) = pb.finish() {
            self.stroke_path(&p);
        }
    }
    fn fill_poly(&mut self, pts: &[(f32, f32)]) {
        if pts.is_empty() {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            pb.line_to(x, y);
        }
        pb.close();
        if let Some(p) = pb.finish() {
            self.fill_path(&p);
        }
    }
    fn circle_stroke(&mut self, cx: f32, cy: f32, r: f32) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            self.stroke_path(&p);
        }
    }
    fn circle_fill(&mut self, cx: f32, cy: f32, r: f32) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            self.fill_path(&p);
        }
    }
    fn ellipse_stroke(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) {
        let mut pb = PathBuilder::new();
        let steps = 28;
        for i in 0..=steps {
            let a = i as f32 * std::f32::consts::TAU / steps as f32;
            let (x, y) = (cx + rx * a.cos(), cy + ry * a.sin());
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        pb.close();
        if let Some(p) = pb.finish() {
            self.stroke_path(&p);
        }
    }
    fn rect_stroke(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        if let Some(p) = rounded_rect(x, y, w, h, r) {
            self.stroke_path(&p);
        }
    }
    fn rect_fill(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        if let Some(p) = rounded_rect(x, y, w, h, r) {
            self.fill_path(&p);
        }
    }
    fn arc(&mut self, cx: f32, cy: f32, r: f32, from: f32, to: f32) {
        let steps = (((to - from).abs() * 14.0).ceil() as usize).max(6);
        let mut pb = PathBuilder::new();
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let a = from + (to - from) * t;
            let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        if let Some(p) = pb.finish() {
            self.stroke_path(&p);
        }
    }
    fn cloud(&mut self, cx: f32, cy: f32, k: f32) {
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 5.8 * k, cy + 3.2 * k);
        pb.cubic_to(cx - 8.5 * k, cy + 3.2 * k, cx - 8.5 * k, cy - 1.2 * k, cx - 5.2 * k, cy - 1.2 * k);
        pb.cubic_to(cx - 4.8 * k, cy - 4.8 * k, cx + 0.5 * k, cy - 5.4 * k, cx + 2.2 * k, cy - 2.0 * k);
        pb.cubic_to(cx + 6.8 * k, cy - 2.4 * k, cx + 7.8 * k, cy + 3.2 * k, cx + 4.4 * k, cy + 3.2 * k);
        pb.close();
        if let Some(p) = pb.finish() {
            self.stroke_path(&p);
        }
    }
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.max(0.0).min(w * 0.5).min(h * 0.5);
    if r <= 0.01 {
        return tiny_skia::Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    let k = 0.55228475 * r;
    let x1 = x + w;
    let y1 = y + h;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x1 - r, y);
    pb.cubic_to(x1 - r + k, y, x1, y + r - k, x1, y + r);
    pb.line_to(x1, y1 - r);
    pb.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
    pb.line_to(x + r, y1);
    pb.cubic_to(x + r - k, y1, x, y1 - r + k, x, y1 - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}
