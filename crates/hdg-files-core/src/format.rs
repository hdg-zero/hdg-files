//! Tailles, dates et permissions lisibles, en français.

/// Taille en unités binaires, comme hdg-disk : `1.5 Mio`.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["Kio", "Mio", "Gio", "Tio", "Pio"];
    if bytes < 1024 {
        return format!("{bytes} o");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1023.95 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let digits = if value < 9.995 {
        2
    } else if value < 99.95 {
        1
    } else {
        0
    };
    format!("{value:.digits$} {}", UNITS[unit]).replace('.', ",")
}

pub fn count(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", grouped(n), if n < 2 { one } else { many })
}

/// Milliers séparés par une espace fine insécable.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() * 2);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    out
}

const MONTHS: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
    "déc.",
];

/// Date courte relative à aujourd'hui : `Aujourd'hui 14:05`, `Hier 09:12`, `3 mars`, `3 mars 2024`.
pub fn date(unix: i64) -> String {
    glib::DateTime::now_local().map_or_else(|_| String::new(), |now| date_from(unix, &now))
}

fn date_from(unix: i64, now: &glib::DateTime) -> String {
    let Some(when) = local(unix) else {
        return "Inconnue".into();
    };
    let (year, month, day) = when.ymd();
    let time = format!("{:02}:{:02}", when.hour(), when.minute());
    if now.ymd() == when.ymd() {
        return format!("Aujourd'hui {time}");
    }
    if now.add_days(-1).is_ok_and(|d| d.ymd() == when.ymd()) {
        return format!("Hier {time}");
    }
    let month = MONTHS[(month - 1) as usize];
    if year == now.year() {
        format!("{day} {month} {time}")
    } else {
        format!("{day} {month} {year}")
    }
}

/// Date complète, pour la fenêtre de propriétés.
pub fn date_full(unix: i64) -> String {
    local(unix).map_or_else(
        || "Inconnue".into(),
        |d| {
            format!(
                "{} {} {} à {:02}:{:02}:{:02}",
                d.day_of_month(),
                MONTHS[(d.month() - 1) as usize],
                d.year(),
                d.hour(),
                d.minute(),
                d.second()
            )
        },
    )
}

fn local(unix: i64) -> Option<glib::DateTime> {
    if unix <= 0 {
        return None;
    }
    glib::DateTime::from_unix_local(unix).ok()
}

/// Permissions façon `ls` : `rwxr-xr-x`.
pub fn mode(mode: u32) -> String {
    (0..9).map(|i| if mode & (0o400 >> i) != 0 { ['r', 'w', 'x'][i % 3] } else { '-' }).collect()
}

/// Durée restante approximative.
pub fn duration(seconds: u64) -> String {
    match seconds {
        0..=4 => "quelques secondes".into(),
        5..=59 => format!("{} s", seconds.div_ceil(5) * 5),
        60..=3599 => format!("{} min", seconds.div_ceil(60)),
        _ => format!("{} h {:02} min", seconds / 3600, seconds % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size(0), "0 o");
        assert_eq!(size(1023), "1023 o");
        assert_eq!(size(1536), "1,50 Kio");
        assert_eq!(size(1024 * 1024 - 1), "1,00 Mio");
        assert_eq!(size(150 * 1024 * 1024), "150 Mio");
    }

    #[test]
    fn counts() {
        assert_eq!(count(0, "élément", "éléments"), "0 élément");
        assert_eq!(count(12345, "élément", "éléments"), "12\u{202f}345 éléments");
    }

    #[test]
    fn relative_dates() {
        let now = glib::DateTime::from_local(2026, 3, 1, 12, 0, 0.0).unwrap();
        let at = |y, mo, d| {
            let when = glib::DateTime::from_local(y, mo, d, 9, 5, 0.0).unwrap();
            date_from(when.to_unix(), &now)
        };
        assert_eq!(at(2026, 3, 1), "Aujourd'hui 09:05");
        assert_eq!(at(2026, 2, 28), "Hier 09:05");
        assert_eq!(at(2026, 1, 3), "3 janv. 09:05");
        assert_eq!(at(2024, 8, 3), "3 août 2024");
        assert_eq!(date_from(0, &now), "Inconnue");
    }

    #[test]
    fn modes_and_durations() {
        assert_eq!(mode(0o100754), "rwxr-xr--");
        assert_eq!(duration(61), "2 min");
        assert_eq!(duration(3700), "1 h 01 min");
    }
}
