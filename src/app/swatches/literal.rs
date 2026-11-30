use image::Rgba;

#[derive(Clone, Copy)]
enum Space {
    Rgb,
    Hsl,
    Hwb,
}

pub(super) struct Literal<'a> {
    pub text: &'a str,
    pub color: Rgba<u8>,
    space: Option<Space>,
}

fn identifier(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-')
}

pub(super) fn scan(source: &str) -> impl Iterator<Item = (i32, i32, Literal<'_>)> {
    let mut previous = None;
    let mut offset = 0;
    let mut consumed = 0;
    let mut spaces = 0;
    source.char_indices().filter_map(move |(at, c)| {
        let before = previous.replace(c);
        let start = offset;
        offset += c.len_utf16() as i32;
        let padding = spaces;
        spaces = if c == ' ' { (spaces + 1).min(4) } else { 0 };
        if at < consumed || before.is_some_and(|c| identifier(c) || c == '#') {
            return None;
        }
        let tail = &source[at..];
        let literal = match c {
            '#' => {
                let digits = tail[1..].bytes().take_while(u8::is_ascii_hexdigit).count();
                if !matches!(digits, 3 | 4 | 6 | 8) {
                    return None;
                }
                hex(tail.get(..digits + 1)?)?
            }
            'r' | 'R' | 'h' | 'H' => {
                let name_len = tail
                    .bytes()
                    .take(5)
                    .take_while(u8::is_ascii_alphabetic)
                    .count();
                let name = tail.get(..name_len)?;
                let space = match name.to_ascii_lowercase().as_str() {
                    "rgb" | "rgba" => Space::Rgb,
                    "hsl" | "hsla" => Space::Hsl,
                    "hwb" => Space::Hwb,
                    _ => return None,
                };
                let arguments = tail.get(name_len..)?.strip_prefix('(')?;
                let close = arguments.bytes().take(160).position(|b| b == b')')?;
                function(&tail[..name_len + close + 2], space)?
            }
            _ => return None,
        };
        consumed = at + literal.text.len();
        if source[consumed..].chars().next().is_some_and(identifier) {
            return None;
        }
        Some((start, padding, literal))
    })
}

fn hex(text: &str) -> Option<Literal<'_>> {
    let digits = text.strip_prefix('#')?;
    let short = digits.len() <= 4;
    let mut rgba = [255; 4];
    for (slot, part) in rgba
        .iter_mut()
        .zip(digits.as_bytes().chunks(if short { 1 } else { 2 }))
    {
        let value = u8::from_str_radix(std::str::from_utf8(part).ok()?, 16).ok()?;
        *slot = if short { value * 17 } else { value };
    }
    Some(Literal {
        text,
        color: Rgba(rgba),
        space: None,
    })
}

fn number(text: &str) -> Option<f64> {
    let value: f64 = text.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

fn percentage(text: &str) -> Option<f64> {
    Some((number(text.trim().strip_suffix('%')?)? / 100.0).clamp(0.0, 1.0))
}

fn hue(text: &str) -> Option<f64> {
    let text = text.to_ascii_lowercase();
    for (suffix, turn) in [
        ("grad", 400.0),
        ("rad", std::f64::consts::TAU),
        ("deg", 360.0),
        ("turn", 1.0),
    ] {
        if let Some(value) = text.strip_suffix(suffix) {
            return Some(number(value)?.rem_euclid(turn) / turn);
        }
    }
    Some(number(&text)?.rem_euclid(360.0) / 360.0)
}

fn arguments(text: &str) -> Option<([&str; 3], Option<&str>, bool)> {
    let (_, args) = text.strip_suffix(')')?.split_once('(')?;
    if args.contains(',') {
        let mut parts = args.split(',').map(str::trim);
        let channels = [parts.next()?, parts.next()?, parts.next()?];
        let alpha = parts.next();
        return parts.next().is_none().then_some((channels, alpha, true));
    }
    let (channels, alpha) = args
        .split_once('/')
        .map_or((args, None), |(channels, alpha)| {
            (channels, Some(alpha.trim()))
        });
    let mut parts = channels.split_whitespace();
    let channels = [parts.next()?, parts.next()?, parts.next()?];
    parts.next().is_none().then_some((channels, alpha, false))
}

fn unit_channel(text: &str, scale: f64) -> Option<f64> {
    if text.ends_with('%') {
        percentage(text)
    } else {
        Some((number(text)? / scale).clamp(0.0, 1.0))
    }
}

fn from_hue(hue: f64, low: f64, chroma: f64) -> [f64; 3] {
    [5.0, 3.0, 1.0].map(|shift| {
        let k = (hue * 6.0 + shift).rem_euclid(6.0);
        low + chroma * (1.0 - (4.0 - k).min(k).clamp(0.0, 1.0))
    })
}

fn function(text: &str, space: Space) -> Option<Literal<'_>> {
    let ([x, y, z], alpha, comma) = arguments(text)?;
    let rgb = match space {
        Space::Rgb => [
            unit_channel(x, 255.0)?,
            unit_channel(y, 255.0)?,
            unit_channel(z, 255.0)?,
        ],
        Space::Hsl => {
            let light = percentage(z)?;
            let chroma = (1.0 - (2.0 * light - 1.0).abs()) * percentage(y)?;
            from_hue(hue(x)?, light - chroma / 2.0, chroma)
        }
        Space::Hwb if !comma => {
            let hue = hue(x)?;
            let white = percentage(y)?;
            let black = percentage(z)?;
            let sum = white + black;
            if sum >= 1.0 {
                [white / sum; 3]
            } else {
                from_hue(hue, white, 1.0 - sum)
            }
        }
        Space::Hwb => return None,
    };
    let alpha = match alpha {
        Some(value) => unit_channel(value, 1.0)?,
        None => 1.0,
    };
    let [r, g, b] = rgb;
    Some(Literal {
        text,
        color: Rgba([r, g, b, alpha].map(|value| (value * 255.0).round() as u8)),
        space: Some(space),
    })
}

fn decimal(value: f64) -> String {
    format!("{value:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

impl Literal<'_> {
    pub(super) fn with_color(&self, Rgba([r, g, b, a]): Rgba<u8>) -> String {
        let Some(space) = self.space else {
            let digits = &self.text[1..];
            let include_alpha = a != 255 || matches!(digits.len(), 4 | 8);
            let values = &[r, g, b, a][..if include_alpha { 4 } else { 3 }];
            let short = digits.len() <= 4 && values.iter().all(|&value| value % 17 == 0);
            let mut result = String::from("#");
            for &value in values {
                use std::fmt::Write;
                if short {
                    let _ = write!(result, "{:x}", value / 17);
                } else {
                    let _ = write!(result, "{value:02x}");
                }
            }
            if digits.bytes().any(|byte| byte.is_ascii_uppercase()) {
                result.make_ascii_uppercase();
            }
            return result;
        };
        let (old_channels, old_alpha, comma) = arguments(self.text).expect("validated color");
        let name = &self.text[..self.text.find('(').expect("validated color")];
        let [red, green, blue] = [r, g, b].map(|value| f64::from(value) / 255.0);
        let percent = |value| format!("{}%", decimal(value * 100.0));
        let channels = match space {
            Space::Rgb => std::array::from_fn(|index| {
                let value = [r, g, b][index];
                if old_channels[index].ends_with('%') {
                    percent(f64::from(value) / 255.0)
                } else {
                    value.to_string()
                }
            }),
            Space::Hsl | Space::Hwb => {
                let low = red.min(green).min(blue);
                let high = red.max(green).max(blue);
                let delta = high - low;
                let hue = if delta == 0.0 {
                    hue(old_channels[0]).unwrap_or(0.0)
                } else if high == red {
                    ((green - blue) / delta).rem_euclid(6.0) / 6.0
                } else if high == green {
                    ((blue - red) / delta + 2.0) / 6.0
                } else {
                    ((red - green) / delta + 4.0) / 6.0
                };
                let format_hue = |unit, turn| format!("{}{unit}", decimal(hue * turn));
                let old_hue = old_channels[0].to_ascii_lowercase();
                let hue_text = if old_hue.ends_with("turn") {
                    format!("{hue:.6}turn")
                } else if old_hue.ends_with("grad") {
                    format_hue("grad", 400.0)
                } else if old_hue.ends_with("rad") {
                    format!("{:.6}rad", hue * std::f64::consts::TAU)
                } else {
                    format_hue(if old_hue.ends_with("deg") { "deg" } else { "" }, 360.0)
                };
                if matches!(space, Space::Hwb) {
                    [hue_text, percent(low), percent(1.0 - high)]
                } else {
                    let light = (high + low) / 2.0;
                    let saturation = if delta == 0.0 {
                        0.0
                    } else {
                        delta / (1.0 - (2.0 * light - 1.0).abs())
                    };
                    [hue_text, percent(saturation), percent(light)]
                }
            }
        };
        let mut result = String::from(name);
        let with_alpha = old_alpha.is_some() || a != 255;
        if comma && with_alpha && name.len() == 3 {
            result.push(if name.as_bytes()[2].is_ascii_uppercase() {
                'A'
            } else {
                'a'
            });
        }
        result.push('(');
        result.push_str(&channels.join(if comma { ", " } else { " " }));
        if with_alpha {
            let alpha = f64::from(a) / 255.0;
            result.push_str(if comma { ", " } else { " / " });
            if let Some(old) = old_alpha.filter(|_| a == self.color.0[3]) {
                result.push_str(old);
            } else if old_alpha.is_some_and(|value| value.ends_with('%')) {
                result.push_str(&percent(alpha));
            } else {
                result.push_str(&decimal(alpha));
            }
        }
        result.push(')');
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_color_notations_and_uses_utf16_offsets() {
        let source = "한😀 #fa38 #1100AA80 rgb(255, 0, 0) RGBA(0 100% 0 / 50%) \
                      hsl(.5turn 100% 50%) hsla(240deg, 100%, 50%, .25) hwb(60 0% 0%) \
                      rgb(3, 4) not_rgb(1 2 3) #12345 #120oops one#abc";
        let values: Vec<_> = scan(source)
            .map(|(start, _, color)| (start, color.color.0))
            .collect();
        assert_eq!(values[0].0, 4);
        assert_eq!(
            values
                .into_iter()
                .map(|(_, value)| value)
                .collect::<Vec<_>>(),
            [
                [255, 170, 51, 136],
                [17, 0, 170, 128],
                [255, 0, 0, 255],
                [0, 255, 0, 128],
                [0, 255, 255, 255],
                [0, 0, 255, 64],
                [255, 255, 0, 255],
            ]
        );
    }

    #[test]
    fn changes_round_trip_in_the_original_color_notation() {
        for (original, prefix) in [
            ("#F42", "#"),
            ("#0000", "#"),
            ("rgb(0%, 0%, 0%)", "rgba("),
            ("RGB(0 0 0 / 1%)", "RGB("),
            ("hsl(0, 0%, 0%)", "hsla("),
            ("HSL(0turn 0% 0%)", "HSL("),
            ("hwb(0rad 0% 0%)", "hwb("),
        ] {
            let color = Rgba([51, 135, 184, 148]);
            let value = scan(original).next().unwrap().2.with_color(color);
            assert!(value.starts_with(prefix), "{value}");
            assert_eq!(scan(&value).next().unwrap().2.color, color, "{value}");
        }
    }
}
