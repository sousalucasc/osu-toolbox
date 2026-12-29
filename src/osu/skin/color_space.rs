//! sRGB, HSV, HSL and OKLCH, and what to store for a color sRGB can't show.

use super::color::Rgb;

/// The most chroma a field takes, well past sRGB.
pub const FIELD_MAX_CHROMA: f32 = 0.4;
/// Past the widest color of sRGB, which is under 0.33.
const CHROMA_SEARCH_CEILING: f32 = 0.5;
/// The figures of CSS Color 4's gamut mapping.
const NOTICEABLE_DIFFERENCE: f32 = 0.02;
const CHROMA_PRECISION: f32 = 0.0001;
/// What rounding can push a channel past its ends.
const ROUNDING_TOLERANCE: f32 = 0.0001;
/// Halvings that bring a search well under what a byte can show.
const BISECTION_STEPS: u32 = 24;
/// The degrees of a whole turn of hue.
pub const FULL_TURN: f32 = 360.0;

/// Red, green and blue from 0 to 1.
pub type UnitRgb = [f32; 3];

/// Hue in degrees, the rest from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

/// Hue in degrees, the rest from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Hsl {
    pub h: f32,
    pub s: f32,
    pub l: f32,
}

/// Lightness from 0 to 1, chroma from 0 up, hue in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Oklch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

pub fn to_floats(rgb: Rgb) -> UnitRgb {
    rgb.map(|value| f32::from(value) / 255.0)
}

pub fn to_bytes(rgb: UnitRgb) -> Rgb {
    rgb.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub fn hsv_to_rgb(hsv: Hsv) -> UnitRgb {
    let chroma = hsv.v * hsv.s;
    from_hue_and_chroma(hsv.h, chroma, hsv.v - chroma)
}

pub fn rgb_to_hsv(rgb: UnitRgb) -> Hsv {
    let (low, high) = lowest_and_highest(rgb);
    let chroma = high - low;
    Hsv {
        h: hue_of(rgb, high, chroma),
        s: if high > 0.0 { chroma / high } else { 0.0 },
        v: high,
    }
}

pub fn hsl_to_rgb(hsl: Hsl) -> UnitRgb {
    let chroma = (1.0 - (2.0 * hsl.l - 1.0).abs()) * hsl.s;
    from_hue_and_chroma(hsl.h, chroma, hsl.l - chroma / 2.0)
}

pub fn rgb_to_hsl(rgb: UnitRgb) -> Hsl {
    let (low, high) = lowest_and_highest(rgb);
    let chroma = high - low;
    let l = (high + low) / 2.0;
    let room = 1.0 - (2.0 * l - 1.0).abs();
    Hsl {
        h: hue_of(rgb, high, chroma),
        s: if room > 0.0 {
            (chroma / room).min(1.0)
        } else {
            0.0
        },
        l,
    }
}

pub fn rgb_to_oklch(rgb: UnitRgb) -> Oklch {
    let [l, a, b] = linear_to_oklab(rgb.map(decode_gamma));
    Oklch {
        l,
        c: a.hypot(b),
        h: b.atan2(a).to_degrees().rem_euclid(FULL_TURN),
    }
}

/// Outside 0 to 1 when sRGB can't show the color.
pub fn oklch_to_linear(color: Oklch) -> UnitRgb {
    oklab_to_linear(oklab_of(color))
}

/// From a linear channel to the one that is stored.
pub fn encode_gamma(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

pub fn is_in_srgb(color: Oklch) -> bool {
    is_linear_in_srgb(oklch_to_linear(color))
}

/// The most chroma sRGB can show at this lightness and hue.
pub fn max_chroma(l: f32, h: f32) -> f32 {
    // Black and white have none, which the rounding tolerance would hide.
    if l <= 0.0 || l >= 1.0 {
        return 0.0;
    }
    let (mut inside, mut outside) = (0.0, CHROMA_SEARCH_CEILING);
    for _ in 0..BISECTION_STEPS {
        let c = (inside + outside) / 2.0;
        if is_in_srgb(Oklch { l, c, h }) {
            inside = c;
        } else {
            outside = c;
        }
    }
    inside
}

/// The closest color sRGB can show, as browsers pick it (CSS Color 4).
pub fn gamut_map(color: Oklch) -> UnitRgb {
    if color.l >= 1.0 {
        return [1.0; 3];
    }
    if color.l <= 0.0 {
        return [0.0; 3];
    }
    // Far past any color the channels stop being numbers and the search
    // would never end.
    let color = Oklch {
        c: color.c.min(CHROMA_SEARCH_CEILING),
        ..color
    };
    if is_in_srgb(color) {
        return oklch_to_linear(color).map(encode_gamma);
    }
    let clipped = clip_to_srgb(color);
    if delta_e_ok(clipped, color) < NOTICEABLE_DIFFERENCE {
        return clipped.map(encode_gamma);
    }
    reduce_chroma_until_close(color).map(encode_gamma)
}

/// Gives up only as much chroma as it takes for cutting the channels to go
/// unseen, which keeps more color than stopping at the edge of sRGB.
fn reduce_chroma_until_close(color: Oklch) -> UnitRgb {
    let mut clipped = clip_to_srgb(color);
    let (mut low, mut high) = (0.0, color.c);
    let mut low_is_in_srgb = true;
    while high - low > CHROMA_PRECISION {
        let c = (low + high) / 2.0;
        let candidate = Oklch { c, ..color };
        if low_is_in_srgb && is_in_srgb(candidate) {
            low = c;
            continue;
        }
        clipped = clip_to_srgb(candidate);
        let off = delta_e_ok(clipped, candidate);
        if off >= NOTICEABLE_DIFFERENCE {
            high = c;
        } else if NOTICEABLE_DIFFERENCE - off < CHROMA_PRECISION {
            break;
        } else {
            low_is_in_srgb = false;
            low = c;
        }
    }
    clipped
}

/// The purest color of a hue.
pub fn pure_hue(hue: f32) -> Rgb {
    to_bytes(hsv_to_rgb(Hsv {
        h: hue,
        s: 1.0,
        v: 1.0,
    }))
}

/// `#rrggbb`, with or without the `#`.
pub fn parse_hex(text: &str) -> Option<Rgb> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    let is_hex = digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    if digits.len() != 6 || !is_hex {
        return None;
    }
    let number = u32::from_str_radix(digits, 16).ok()?;
    let [_, red, green, blue] = number.to_be_bytes();
    Some([red, green, blue])
}

pub fn format_hex(rgb: Rgb) -> String {
    let [red, green, blue] = rgb;
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// `oklch(62% 0.18 25)`. The lightness can also be written from 0 to 1.
pub fn parse_oklch(text: &str) -> Option<Oklch> {
    let text = text.trim().to_ascii_lowercase();
    let inside = text.strip_prefix("oklch(")?.strip_suffix(')')?;
    let mut parts = inside.split_whitespace();
    let l = parse_lightness(parts.next()?)?;
    let c = parse_number(parts.next()?)?;
    let hue = parts.next()?;
    let h = parse_number(hue.strip_suffix("deg").unwrap_or(hue))?;
    parts.next().is_none().then_some(Oklch {
        l: l.clamp(0.0, 1.0),
        c: c.clamp(0.0, FIELD_MAX_CHROMA),
        h: h.rem_euclid(FULL_TURN),
    })
}

pub fn format_oklch(color: Oklch) -> String {
    let Oklch { l, c, h } = color;
    format!("oklch({:.0}% {c:.3} {h:.0})", l * 100.0)
}

fn lowest_and_highest([r, g, b]: UnitRgb) -> (f32, f32) {
    (r.min(g).min(b), r.max(g).max(b))
}

/// 0 for greys, which have no hue.
fn hue_of([r, g, b]: UnitRgb, high: f32, chroma: f32) -> f32 {
    if chroma <= 0.0 {
        return 0.0;
    }
    let sixth = if high == r {
        ((g - b) / chroma).rem_euclid(6.0)
    } else if high == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    sixth * 60.0
}

fn from_hue_and_chroma(hue: f32, chroma: f32, base: f32) -> UnitRgb {
    let sixth = hue.rem_euclid(FULL_TURN) / 60.0;
    let second = chroma * (1.0 - (sixth % 2.0 - 1.0).abs());
    let [r, g, b] = match sixth as u8 {
        0 => [chroma, second, 0.0],
        1 => [second, chroma, 0.0],
        2 => [0.0, chroma, second],
        3 => [0.0, second, chroma],
        4 => [second, 0.0, chroma],
        _ => [chroma, 0.0, second],
    };
    [r + base, g + base, b + base]
}

fn decode_gamma(stored: f32) -> f32 {
    if stored <= 0.040_45 {
        stored / 12.92
    } else {
        ((stored + 0.055) / 1.055).powf(2.4)
    }
}

// The matrices are Björn Ottosson's, from the post that introduced OKLab.
fn linear_to_oklab([r, g, b]: UnitRgb) -> UnitRgb {
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// The linear channels of an OKLab color.
pub fn oklab_to_linear([lightness, a, b]: UnitRgb) -> UnitRgb {
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

fn oklab_of(color: Oklch) -> UnitRgb {
    let (sin, cos) = color.h.to_radians().sin_cos();
    [color.l, color.c * cos, color.c * sin]
}

pub fn is_linear_in_srgb(linear: UnitRgb) -> bool {
    linear
        .iter()
        .all(|value| (-ROUNDING_TOLERANCE..=1.0 + ROUNDING_TOLERANCE).contains(value))
}

/// Each channel cut to what sRGB has, still linear.
fn clip_to_srgb(color: Oklch) -> UnitRgb {
    oklch_to_linear(color).map(|value| value.clamp(0.0, 1.0))
}

/// How far apart two colors look (deltaEOK).
fn delta_e_ok(linear: UnitRgb, color: Oklch) -> f32 {
    let [l1, a1, b1] = linear_to_oklab(linear);
    let [l2, a2, b2] = oklab_of(color);
    ((l1 - l2).powi(2) + (a1 - a2).powi(2) + (b1 - b2).powi(2)).sqrt()
}

fn parse_number(text: &str) -> Option<f32> {
    let number: f32 = text.parse().ok()?;
    number.is_finite().then_some(number)
}

fn parse_lightness(text: &str) -> Option<f32> {
    match text.strip_suffix('%') {
        Some(percent) => parse_number(percent).map(|value| value / 100.0),
        None => parse_number(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A spread of the whole cube, its corners included.
    fn some_colors() -> impl Iterator<Item = Rgb> {
        let steps = [0u8, 1, 17, 64, 127, 128, 200, 254, 255];
        steps.into_iter().flat_map(move |r| {
            steps
                .into_iter()
                .flat_map(move |g| steps.into_iter().map(move |b| [r, g, b]))
        })
    }

    fn assert_close(found: f32, expected: f32, within: f32) {
        assert!(
            (found - expected).abs() <= within,
            "{found} is not within {within} of {expected}"
        );
    }

    #[test]
    fn pure_red_is_the_known_oklch() {
        let red = rgb_to_oklch(to_floats([255, 0, 0]));
        assert_close(red.l, 0.628, 0.0005);
        assert_close(red.c, 0.2577, 0.0001);
        assert_close(red.h, 29.23, 0.01);
    }

    #[test]
    fn colors_survive_a_trip_through_oklch() {
        for rgb in some_colors() {
            let color = rgb_to_oklch(to_floats(rgb));
            let back = oklch_to_linear(color).map(encode_gamma);
            assert_eq!(to_bytes(back), rgb);
            assert!(is_in_srgb(color), "{rgb:?}");
        }
    }

    #[test]
    fn colors_survive_a_trip_through_hsv_and_hsl() {
        for rgb in some_colors() {
            assert_eq!(to_bytes(hsv_to_rgb(rgb_to_hsv(to_floats(rgb)))), rgb);
            assert_eq!(to_bytes(hsl_to_rgb(rgb_to_hsl(to_floats(rgb)))), rgb);
        }
    }

    #[test]
    fn hsv_and_hsl_name_a_known_color() {
        let orange = to_floats([255, 128, 0]);
        let hsv = rgb_to_hsv(orange);
        assert_close(hsv.h, 30.1, 0.1);
        assert_close(hsv.s, 1.0, 0.001);
        assert_close(hsv.v, 1.0, 0.001);
        let hsl = rgb_to_hsl(orange);
        assert_close(hsl.s, 1.0, 0.001);
        assert_close(hsl.l, 0.5, 0.001);
    }

    #[test]
    fn a_full_turn_of_hue_is_the_same_color() {
        let at = |h| to_bytes(hsv_to_rgb(Hsv { h, s: 1.0, v: 1.0 }));
        assert_eq!(at(360.0), at(0.0));
        assert_eq!(at(0.0), [255, 0, 0]);
    }

    #[test]
    fn max_chroma_is_on_the_edge_of_srgb() {
        for h in (0..360).step_by(15) {
            for l in [0.1, 0.3, 0.5, 0.7, 0.9] {
                let h = h as f32;
                let c = max_chroma(l, h);
                assert!(is_in_srgb(Oklch { l, c, h }), "inside at {l} {h}");
                let past = Oklch { l, c: c + 0.001, h };
                assert!(!is_in_srgb(past), "outside past the edge at {l} {h}");
            }
        }
    }

    #[test]
    fn gamut_mapping_keeps_lightness_and_hue() {
        for h in (0..360).step_by(15) {
            for l in [0.3, 0.5, 0.7, 0.9] {
                let wanted = Oklch {
                    l,
                    c: 0.4,
                    h: h as f32,
                };
                let mapped = gamut_map(wanted);
                assert!(mapped.iter().all(|v| (0.0..=1.0).contains(v)));
                // Same lightness and hue, give or take what browsers allow:
                // a difference nobody can see.
                let found = rgb_to_oklch(mapped);
                let same_l_and_h = Oklch {
                    c: found.c,
                    ..wanted
                };
                let off = delta_e_ok(mapped.map(decode_gamma), same_l_and_h);
                assert!(off <= 0.021, "hue {h} at {l} is off by {off}");
            }
        }
    }

    #[test]
    fn gamut_mapping_leaves_a_color_srgb_shows() {
        let rgb = [12, 200, 90];
        let color = rgb_to_oklch(to_floats(rgb));
        assert_eq!(to_bytes(gamut_map(color)), rgb);
    }

    #[test]
    fn lightness_at_an_end_maps_to_white_and_black() {
        let at = |l| to_bytes(gamut_map(Oklch { l, c: 0.3, h: 40.0 }));
        assert_eq!(at(1.0), [255, 255, 255]);
        assert_eq!(at(0.0), [0, 0, 0]);
    }

    #[test]
    fn hex_is_read_only_when_whole() {
        assert_eq!(parse_hex("#12ab0F"), Some([0x12, 0xab, 0x0f]));
        assert_eq!(parse_hex(" 12ab0f "), Some([0x12, 0xab, 0x0f]));
        for partial in ["", "#", "#fff", "#12345", "#1234567", "#gg0000", "+1+2+3"] {
            assert_eq!(parse_hex(partial), None, "{partial}");
        }
        assert_eq!(format_hex([1, 171, 15]), "#01ab0f");
    }

    #[test]
    fn oklch_text_is_read_and_written() {
        let expected = Oklch {
            l: 0.62,
            c: 0.18,
            h: 25.0,
        };
        assert_eq!(parse_oklch("oklch(62% 0.18 25)"), Some(expected));
        assert_eq!(parse_oklch(" OKLCH( 0.62  0.18 25deg ) "), Some(expected));
        assert_eq!(format_oklch(expected), "oklch(62% 0.180 25)");
        for bad in [
            "oklch(62% 0.18 2",
            "oklch(62% 0.18)",
            "62% 0.18 25",
            "oklch(a b c)",
        ] {
            assert_eq!(parse_oklch(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_huge_chroma_is_mapped_without_hanging() {
        let (done, mapped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let huge = Oklch {
                l: 0.5,
                c: 1e15,
                h: 30.0,
            };
            done.send(gamut_map(huge)).ok();
        });
        let mapped = mapped.recv_timeout(std::time::Duration::from_secs(2));
        assert!(mapped.is_ok(), "gamut_map did not end");
    }

    #[test]
    fn oklch_text_out_of_range_is_brought_into_range() {
        let read = |text| parse_oklch(text).unwrap();
        assert_eq!(read("oklch(62% 0.1 -30)").h, 330.0);
        assert_eq!(read("oklch(62% 0.1 725)").h, 5.0);
        assert_eq!(read("oklch(200% -1 25)").l, 1.0);
        assert_eq!(read("oklch(200% -1 25)").c, 0.0);
        assert_eq!(read("oklch(-5% 1000000000000000 30)").l, 0.0);
        assert_eq!(read("oklch(50% 1000000000000000 30)").c, 0.4);
    }

    #[test]
    fn black_and_white_have_no_chroma() {
        for h in (0..360).step_by(5) {
            for l in [-0.1, 0.0, 1.0, 1.1] {
                assert_eq!(max_chroma(l, h as f32), 0.0, "{l} {h}");
            }
        }
    }
}
