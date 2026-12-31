//! Read UTC recurrence vectors from stdin for independent differential checks.
use chronoweave::{
    core::{CivilDateTime, Utc},
    rrule::{Rule, Start, TimeDomain},
};
use std::{
    error::Error,
    io::{self, BufRead as _, Write as _},
};

fn civil(value: &str) -> Result<CivilDateTime, Box<dyn Error>> {
    if value.len() != 15 || !value.is_ascii() || value.as_bytes()[8] != b'T' {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected YYYYMMDDTHHMMSS").into());
    }
    Ok(CivilDateTime::new(
        value[0..4].parse()?,
        value[4..6].parse()?,
        value[6..8].parse()?,
        value[9..11].parse()?,
        value[11..13].parse()?,
        value[13..15].parse()?,
    )?)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut parts = line.split('|');
        let start = civil(parts.next().ok_or("missing DTSTART")?)?;
        let rule = Rule::parse(parts.next().ok_or("missing RRULE")?)?;
        let limit: usize = parts.next().ok_or("missing limit")?.parse()?;
        for (index, instant) in rule
            .cursor(Start::new(start, TimeDomain::Utc), &Utc)?
            .take(limit)
            .enumerate()
        {
            if index > 0 {
                write!(out, ",")?;
            }
            write!(out, "{}", instant?.instant.0)?;
        }
        writeln!(out)?;
    }
    out.flush()?;
    Ok(())
}
