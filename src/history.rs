use crate::model::Battery;
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub const DAY: u64 = 86400;
pub const MAX_GAP: u64 = 600;
const KEEP: u64 = 30 * DAY;
const MAX_SAMPLES: usize = 21601;
const READ_LIMIT: u64 = 4_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub at: u64,
    pub percent: u8,
    pub charging: bool,
    pub millivolts: Option<u16>,
}

#[derive(Clone, Copy, Debug)]
pub struct Estimate {
    pub hours: f64,
    pub rate: f64,
    pub observed_hours: f64,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Default)]
pub struct History {
    pub samples: Vec<Sample>,
    path: Option<PathBuf>,
    pub error: Option<String>,
    last_compact: u64,
}

impl History {
    pub fn load() -> Self {
        let Some(root) = std::env::var_os("LOCALAPPDATA") else {
            return Self {
                error: Some("Local history folder unavailable".into()),
                ..Self::default()
            };
        };
        let path = PathBuf::from(root)
            .join("PulsarBatteryLite")
            .join("battery.csv");
        let mut result = Self {
            path: Some(path.clone()),
            ..Self::default()
        };
        match fs::File::open(&path) {
            Ok(file) => {
                let mut contents = String::new();
                if let Err(e) = file.take(READ_LIMIT).read_to_string(&mut contents) {
                    result.error = Some(e.to_string());
                } else {
                    // A capped read can end mid-row ("…,9" of "…,95"); drop that fragment.
                    if contents.len() as u64 == READ_LIMIT {
                        contents.truncate(contents.rfind('\n').map_or(0, |i| i + 1));
                    }
                    result.samples = parse(&contents, now());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => result.error = Some(e.to_string()),
        }
        result
    }
    pub fn record(&mut self, at: u64, b: Battery) {
        if self.samples.last().is_some_and(|s| s.at >= at) {
            return;
        }
        self.samples.push(Sample {
            at,
            percent: b.percent,
            charging: b.charging,
            millivolts: b.millivolts,
        });
        self.samples.retain(|s| at.saturating_sub(s.at) <= KEEP);
        if self.samples.len() > MAX_SAMPLES {
            self.samples.drain(..self.samples.len() - MAX_SAMPLES);
        }
        // Append one small row per reading; compact atomically at startup and
        // once a day instead of rewriting a month of samples every two minutes.
        if let Some(path) = &self.path {
            let compact = self.last_compact == 0 || at.saturating_sub(self.last_compact) >= DAY;
            let save = (|| -> std::io::Result<()> {
                fs::create_dir_all(path.parent().unwrap())?;
                if !compact {
                    let mut file = fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)?;
                    writeln!(file, "{}", row(self.samples.last().unwrap()))?;
                    return file.flush();
                }
                let temp = path.with_extension("csv.tmp");
                let mut file = fs::File::create(&temp)?;
                writeln!(
                    file,
                    "# pulsar-battery-lite history v2; epoch,percent,charging,millivolts"
                )?;
                for s in &self.samples {
                    writeln!(file, "{}", row(s))?;
                }
                file.flush()?;
                drop(file);
                fs::rename(temp, path)
            })();
            if save.is_ok() && compact {
                self.last_compact = at;
            }
            if save.is_err() {
                self.last_compact = 0;
            }
            self.error = save
                .err()
                .map(|e| format!("History could not be saved: {e}"));
        }
    }
}

fn row(s: &Sample) -> String {
    let mv = s.millivolts.map_or(String::new(), |v| v.to_string());
    format!("{},{},{},{mv}", s.at, s.percent, u8::from(s.charging))
}

/// Reads v1 rows (`epoch,percent,charging`) and v2 rows with a trailing, possibly
/// empty, millivolt column.
pub fn parse(contents: &str, at: u64) -> Vec<Sample> {
    let mut result: Vec<Sample> = Vec::new();
    for line in contents.lines().filter(|s| !s.starts_with('#')) {
        let mut p = line.split(',');
        let (Some(t), Some(v), Some(c)) = (p.next(), p.next(), p.next()) else {
            continue;
        };
        let (Ok(t), Ok(v)) = (t.parse::<u64>(), v.parse::<u8>()) else {
            continue;
        };
        let millivolts = match p.next() {
            None | Some("") => None,
            Some(mv) => match mv.parse::<u16>() {
                Ok(mv) if (1001..6000).contains(&mv) => Some(mv),
                _ => continue,
            },
        };
        if p.next().is_some()
            || v > 100
            || !matches!(c, "0" | "1")
            || t > at
            || at - t > KEEP
            || result.last().is_some_and(|s| s.at >= t)
        {
            continue;
        }
        result.push(Sample {
            at: t,
            percent: v,
            charging: c == "1",
            millivolts,
        });
    }
    if result.len() > MAX_SAMPLES {
        result.drain(..result.len() - MAX_SAMPLES);
    }
    result
}

pub fn estimate(samples: &[Sample], at: u64) -> Option<Estimate> {
    let last = *samples.last()?;
    if last.charging || at.saturating_sub(last.at) > MAX_GAP || last.at > at {
        return None;
    }
    let mut start = samples.len() - 1;
    while start > 0 {
        let previous = samples[start - 1];
        let current = samples[start];
        if previous.charging
            || current.at <= previous.at
            || current.at - previous.at > MAX_GAP
            || last.at - previous.at > 6 * 3600
            || current.percent > previous.percent
        {
            break;
        }
        start -= 1;
    }
    let data = &samples[start..];
    let elapsed = last.at - data[0].at;
    let drop = data[0].percent.saturating_sub(last.percent);
    let mut levels = [false; 101];
    for s in data {
        levels[s.percent as usize] = true;
    }
    if elapsed < 1800 || drop < 5 || levels.iter().filter(|v| **v).count() < 3 {
        return None;
    }
    // Linear fit over the most recent continuous discharge, using real elapsed
    // hours. Refuse flat/noisy/charging data rather than inventing a countdown.
    let n = data.len() as f64;
    let mean_x = data
        .iter()
        .map(|s| (s.at - data[0].at) as f64 / 3600.0)
        .sum::<f64>()
        / n;
    let mean_y = data.iter().map(|s| s.percent as f64).sum::<f64>() / n;
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for s in data {
        let x = (s.at - data[0].at) as f64 / 3600.0 - mean_x;
        let y = s.percent as f64 - mean_y;
        xx += x * x;
        xy += x * y;
        yy += y * y;
    }
    if xx <= 0.0 || yy <= 0.0 {
        return None;
    }
    let rate = -xy / xx;
    let r_squared = xy * xy / (xx * yy);
    let hours = last.percent as f64 / rate;
    if !hours.is_finite() || rate <= 0.0 || r_squared < 0.6 {
        return None;
    }
    Some(Estimate {
        hours,
        rate,
        observed_hours: elapsed as f64 / 3600.0,
    })
}

/// Millivolts per hour over the latest continuous discharge (up to one hour back).
/// Voltage keeps moving while the reported percentage sits on one whole number.
pub fn voltage_trend(samples: &[Sample], at: u64) -> Option<f64> {
    let last = *samples.last()?;
    let last_mv = last.millivolts?;
    if last.charging || at.saturating_sub(last.at) > MAX_GAP || last.at > at {
        return None;
    }
    let mut first = (last.at, last_mv);
    for pair in samples.windows(2).rev() {
        let (previous, current) = (pair[0], pair[1]);
        if previous.charging
            || current.at <= previous.at
            || current.at - previous.at > MAX_GAP
            || last.at - previous.at > 3600
        {
            break;
        }
        if let Some(mv) = previous.millivolts {
            first = (previous.at, mv);
        }
    }
    let hours = (last.at - first.0) as f64 / 3600.0;
    (hours >= 0.25).then(|| (last_mv as f64 - first.1 as f64) / hours)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn series() -> Vec<Sample> {
        (0..=60)
            .map(|i| Sample {
                at: 10000 + i * 120,
                percent: 100 - (i / 6) as u8,
                charging: false,
                millivolts: Some(4180 - i as u16 * 2),
            })
            .collect()
    }
    #[test]
    fn fits_measured_stepwise_discharge() {
        let s = series();
        let e = estimate(&s, s.last().unwrap().at).unwrap();
        assert!((e.rate - 5.0).abs() < 0.15);
        assert!((e.hours - 18.0).abs() < 0.6);
    }
    #[test]
    fn requires_duration_drops_and_multiple_levels() {
        let mut s = series();
        s.iter_mut().for_each(|s| s.percent = 100);
        assert!(estimate(&s, 17200).is_none());
        s.iter_mut()
            .for_each(|s| s.percent = if s.at < 13600 { 100 } else { 95 });
        assert!(estimate(&s, 17200).is_none());
        let short = &series()[..10];
        assert!(estimate(short, short.last().unwrap().at).is_none());
    }
    #[test]
    fn charging_gap_rise_and_staleness_break_the_fit() {
        let s = series();
        let end = s.last().unwrap().at;
        assert!(estimate(&s, end + MAX_GAP + 1).is_none());
        let mut charging = s.clone();
        charging.last_mut().unwrap().charging = true;
        assert!(estimate(&charging, end).is_none());
        let mut gap = s.clone();
        gap.last_mut().unwrap().at += MAX_GAP + 1;
        assert!(estimate(&gap, end + MAX_GAP + 1).is_none());
        let mut rise = s;
        rise.last_mut().unwrap().percent = 95;
        assert!(estimate(&rise, end).is_none());
    }
    #[test]
    fn parser_rejects_corrupt_future_and_out_of_order_rows() {
        assert_eq!(parse("# header\n10000,90,0\n9900,89,0\n10001,101,0\n10002,80,x\n90000,70,0\n10003,85,1,\n10004,84,0,4012\n10005,83,0,41\n",11000),
            vec![Sample{at:10000,percent:90,charging:false,millivolts:None},
                 Sample{at:10003,percent:85,charging:true,millivolts:None},
                 Sample{at:10004,percent:84,charging:false,millivolts:Some(4012)}]);
    }
    #[test]
    fn voltage_trend_uses_the_last_hour_of_discharge() {
        let s = series();
        let end = s.last().unwrap().at;
        // 2 mV per two-minute reading = -60 mV/h.
        assert!((voltage_trend(&s, end).unwrap() + 60.0).abs() < 0.1);
        assert!(voltage_trend(&s[..5], s[4].at).is_none());
        let mut charging = s.clone();
        charging.last_mut().unwrap().charging = true;
        assert!(voltage_trend(&charging, end).is_none());
    }
    #[test]
    fn persistence_round_trip_and_retention() {
        let root = std::env::temp_dir().join(format!(
            "pulsar-history-test-{}-{}",
            std::process::id(),
            now()
        ));
        let path = root.join("battery.csv");
        let mut h = History {
            path: Some(path.clone()),
            ..History::default()
        };
        let b = Battery {
            percent: 80,
            charging: false,
            millivolts: Some(4100),
        };
        h.record(10000, b);
        h.record(10000, b);
        assert_eq!(h.samples.len(), 1);
        h.record(10120, b);
        assert_eq!(parse(&fs::read_to_string(&path).unwrap(), 10120).len(), 2);
        h.record(10120 + KEEP + 1, b);
        assert_eq!(h.samples.len(), 1);
        assert!(h.error.is_none());
        assert_eq!(
            parse(&fs::read_to_string(&path).unwrap(), 10120 + KEEP + 1),
            h.samples
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
