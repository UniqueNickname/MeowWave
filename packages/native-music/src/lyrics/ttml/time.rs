//! Bounded media-time expressions used by lyric TTML. Frame/tick and wall
//! clocks need separate parameters and are not guessed by this profile.
pub(super) const MAX_MS: u64 = 86_400_000;

#[derive(Clone, Copy, Debug)]
enum Position {
    Clock(u64),
    Offset(u64),
}

fn digits(input: &str) -> Option<u64> {
    (!input.is_empty() && input.len() <= 8 && input.bytes().all(|b| b.is_ascii_digit()))
        .then(|| input.parse().ok())
        .flatten()
}

fn decimal(input: &str, scale: u64) -> Option<u64> {
    let (whole, fractional) = input.split_once('.').unwrap_or((input, ""));
    let result = digits(whole)?.checked_mul(scale)?;
    if fractional.is_empty() {
        return (!input.contains('.')).then_some(result);
    }
    let value = digits(fractional)?;
    let denom = 10_u64.pow(fractional.len() as u32);
    result.checked_add((value.checked_mul(scale)? + denom / 2) / denom)
}

fn time(input: &str) -> Option<Position> {
    if let Some(value) = input.strip_suffix("ms") {
        return decimal(value, 1)
            .filter(|v| *v <= MAX_MS)
            .map(Position::Offset);
    }
    if let Some(value) = input.strip_suffix('s') {
        return decimal(value, 1000)
            .filter(|v| *v <= MAX_MS)
            .map(Position::Offset);
    }
    let mut parts = input.rsplit(':');
    let seconds = parts.next()?;
    let minutes = parts.next()?;
    let hours = parts.next();
    if parts.next().is_some() || digits(seconds.split('.').next()?)? >= 60 {
        return None;
    }
    let minutes = digits(minutes)?;
    if hours.is_some() && minutes >= 60 {
        return None;
    }
    let hours = hours.map_or(Some(0), digits)?;
    let ms = hours
        .checked_mul(3_600_000)?
        .checked_add(minutes.checked_mul(60_000)?)?
        .checked_add(decimal(seconds, 1000)?)?;
    (ms <= MAX_MS).then_some(Position::Clock(ms))
}

pub(super) fn expressed(input: &str, origin: u64) -> Option<u64> {
    let value = match time(input)? {
        Position::Clock(clock) => clock,
        Position::Offset(offset) => origin.checked_add(offset)?,
    };
    (value <= MAX_MS).then_some(value)
}

pub(super) fn duration(input: &str) -> Option<u64> {
    match time(input)? {
        Position::Offset(ms) if ms > 0 => Some(ms),
        _ => None,
    }
}
