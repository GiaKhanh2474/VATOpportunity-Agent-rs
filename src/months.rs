pub type Month = i32;

pub fn month_of(year: i32, month: u32) -> Month {
    year * 12 + month as i32 - 1
}

pub fn year(m: Month) -> i32 {
    m.div_euclid(12)
}

pub fn month_number(m: Month) -> u32 {
    (m.rem_euclid(12) + 1) as u32
}

pub fn month_str(m: Month) -> String {
    format!("{:04}-{:02}", year(m), month_number(m))
}

pub fn parse_month(s: &str) -> Option<Month> {
    let (y, m) = s.split_once('-')?;
    let y: i32 = y.parse().ok()?;
    let m: u32 = m.parse().ok()?;
    (1..=12).contains(&m).then(|| month_of(y, m))
}

pub fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        _ => 28,
    }
}

pub const MONTH_ABBR: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub fn abbr(m: Month) -> &'static str {
    MONTH_ABBR[(month_number(m) - 1) as usize]
}

pub fn parse_date_month(s: &str) -> Option<Month> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i32 = s[0..4].parse().ok()?;
    let m: u32 = s[5..7].parse().ok()?;
    let d: u32 = s[8..10].parse().ok()?;
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    Some(month_of(y, m))
}
