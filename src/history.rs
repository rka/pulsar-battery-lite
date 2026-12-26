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

/// Percentage points that must have been observed before estimating.
const MIN_LEARNED: usize = 25;
/// Larger rises without a charging sample mean the mouse was charged unseen.
const GAUGE_NOISE: u8 = 5;

#[derive(Clone, Copy, Debug)]
pub struct Estimate {
    /// Hours of actual use left; time asleep does not count.
    pub use_hours: f64,
    /// Average drain per hour of use from here to empty.
    pub rate: f64,
    /// Calendar hours left at the usual amount of daily use, once a day is known.
    pub wall_hours: Option<f64>,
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
                let mut bytes = Vec::new();
                if let Err(e) = file.take(READ_LIMIT).read_to_end(&mut bytes) {
                    // Saving would replace the unread file, so leave it alone.
                    result.path = None;
                    result.error = Some(format!("History could not be read: {e}"));
                } else {
                    // Damaged rows are skipped by `parse`; keep the rest.
                    let mut contents = String::from_utf8_lossy(&bytes).into_owned();
                    // A capped read can end mid-row ("…,9" of "…,95"); drop that fragment.
                    if bytes.len() as u64 == READ_LIMIT {
                        contents.truncate(contents.rfind('\n').map_or(0, |i| i + 1));
                    }
                    result.samples = parse(&contents, now());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => {
                result.path = None;
                result.error = Some(format!("History could not be read: {e}"));
            }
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

/// Average hours spent on each percentage point, in one direction.
struct Curve {
    hours: [f64; 101],
    visits: [u32; 101],
    /// Smallest change seen, i.e. the gauge's resolution.
    step: u8,
}

impl Curve {
    fn new() -> Self {
        Self {
            hours: [0.0; 101],
            visits: [0; 101],
            step: 100,
        }
    }
    /// Spreads the time spent on one reported level over the points it covers.
    fn add(&mut self, points: std::ops::RangeInclusive<u8>, hours: f64) {
        let count = points.clone().count() as f64;
        for i in points {
            self.hours[i as usize] += hours / count;
            self.visits[i as usize] += 1;
        }
    }
    /// Total hours for the given points, or None while learning.
    fn total(&self, points: std::ops::RangeInclusive<u8>) -> Option<f64> {
        let mean = |i: usize| self.hours[i] / self.visits[i] as f64;
        let known = || (0..=100).filter(|i| self.visits[*i] > 0);
        let learned = known().count();
        if learned < MIN_LEARNED {
            return None;
        }
        // Points never passed through are assumed to be average.
        let typical = known().map(mean).sum::<f64>() / learned as f64;
        Some(
            points
                .map(|i| match self.visits[i as usize] {
                    0 => typical,
                    _ => mean(i as usize),
                })
                .sum(),
        )
    }
}

/// How long this mouse takes to discharge, learned from its own history.
///
/// CrazyLight mice report 5% steps, and the steps are far from equal: one can
/// last an hour near 70% and six near 30%. A line through recent readings is
/// therefore wrong even with enough data, so the time spent on each percentage
/// point is averaged over every recorded discharge instead.
struct Profile {
    curve: Curve,
    /// Hours in use, and hours elapsed, while discharging.
    awake: f64,
    wall: f64,
    level: u8,
    /// Hours of use already spent on the current level.
    spent: f64,
}

impl Profile {
    fn learn(samples: &[Sample]) -> Option<Self> {
        let last = samples.last()?;
        let mut p = Self {
            curve: Curve::new(),
            awake: 0.0,
            wall: 0.0,
            level: last.percent.min(100),
            spent: 0.0,
        };
        // (level, hours of use on it, whether its beginning was observed)
        let mut run: Option<(u8, f64, bool)> = None;
        let mut previous = last.at;
        for s in samples {
            let percent = s.percent.min(100);
            let hours = s.at.saturating_sub(previous) as f64 / 3600.0;
            let in_use = s.at.saturating_sub(previous) <= MAX_GAP;
            previous = s.at;
            if s.charging {
                run = None;
                continue;
            }
            let Some((level, spent, whole)) = &mut run else {
                run = Some((percent, 0.0, percent == 100));
                continue;
            };
            if percent > *level + GAUGE_NOISE {
                run = Some((percent, 0.0, percent == 100));
                continue;
            }
            p.wall += hours;
            if in_use {
                p.awake += hours;
                *spent += hours;
            }
            if percent < *level {
                p.curve.step = p.curve.step.min(*level - percent);
                if *whole {
                    p.curve.add(percent + 1..=*level, *spent);
                }
                run = Some((percent, 0.0, true));
            }
        }
        if let Some((level, spent, _)) = run {
            p.level = level;
            p.spent = spent;
        }
        Some(p)
    }

    /// Hours of use until the gauge falls to `target`, or None while learning.
    fn use_until(&self, target: u8) -> Option<f64> {
        let next = self.level.saturating_sub(self.curve.step).max(target);
        let current = self.curve.total(next + 1..=self.level)?;
        let below = self.curve.total(target + 1..=next)?;
        Some((current - self.spent).max(0.0) + below)
    }

    /// Calendar hours per hour of use.
    fn stretch(&self) -> Option<f64> {
        (self.wall >= 24.0 && self.awake > 0.0).then(|| self.wall / self.awake)
    }
}

pub fn estimate(samples: &[Sample], at: u64) -> Option<Estimate> {
    let last = samples.last()?;
    if last.at > at || at - last.at > MAX_GAP {
        return None;
    }
    let profile = Profile::learn(samples)?;
    let use_hours = profile.use_until(0)?;
    if use_hours <= 0.0 {
        return None;
    }
    Some(Estimate {
        use_hours,
        rate: profile.level as f64 / use_hours,
        wall_hours: profile.stretch().map(|f| use_hours * f),
    })
}

/// Hours until a charging mouse reports 100%, learned from earlier charges.
/// The last step alone can take as long as everything from 45% up to it.
pub fn time_to_full(samples: &[Sample], at: u64) -> Option<f64> {
    let last = samples.last()?;
    if !last.charging || last.at > at || at - last.at > MAX_GAP {
        return None;
    }
    let mut curve = Curve::new();
    // (level, when it was first seen, whether its beginning was observed)
    let mut run: Option<(u8, u64, bool)> = None;
    let mut previous = 0;
    for s in samples {
        let percent = s.percent.min(100);
        // A mouse that went quiet charges on, so the time still counts, but when
        // the level changed in between is unknown.
        let seen = s.at.saturating_sub(previous) <= MAX_GAP;
        previous = s.at;
        run = match run {
            _ if !s.charging => None,
            Some((level, since, whole)) if percent > level => {
                curve.step = curve.step.min(percent - level);
                if whole && seen {
                    curve.add(level..=percent - 1, (s.at - since) as f64 / 3600.0);
                }
                Some((percent, s.at, seen))
            }
            Some((level, _, _)) if percent < level => Some((percent, s.at, false)),
            None => Some((percent, s.at, false)),
            same => same,
        };
    }
    let (level, since, _) = run?;
    if level == 100 {
        return Some(0.0);
    }
    let next = level.saturating_add(curve.step).min(100);
    let current = curve.total(level..=next - 1)?;
    let above = if next < 100 {
        curve.total(next..=99)?
    } else {
        0.0
    };
    Some((current - (at - since) as f64 / 3600.0).max(0.0) + above)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at_level(samples: &mut Vec<Sample>, percent: u8, readings: u64) {
        for _ in 0..readings {
            samples.push(Sample {
                at: samples.last().map_or(10_000, |s| s.at + 120),
                percent,
                charging: false,
                millivolts: None,
            });
        }
    }
    /// 5% steps like the real gauge: an hour each above 50%, three below.
    fn discharge(samples: &mut Vec<Sample>, down_to: u8) {
        for percent in (down_to..=100).rev().step_by(5) {
            at_level(samples, percent, if percent > 50 { 30 } else { 90 });
        }
    }
    fn end(samples: &[Sample]) -> u64 {
        samples.last().unwrap().at
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 0.1, "{a} is not close to {b}");
    }
    #[test]
    fn estimates_from_five_percent_steps() {
        let mut s = Vec::new();
        discharge(&mut s, 75);
        at_level(&mut s, 70, 1);
        // Six 1 h steps learned; the remaining 70% is assumed similar.
        let e = estimate(&s, end(&s)).unwrap();
        close(e.use_hours, 14.0);
        close(e.rate, 5.0);
    }
    #[test]
    fn uses_the_learned_curve_not_a_straight_line() {
        let mut s = Vec::new();
        discharge(&mut s, 5);
        at_level(&mut s, 100, 1);
        // 10 steps of 1 h, 9 of 3 h, and an average step for the unseen last 5%.
        let e = estimate(&s, end(&s)).unwrap();
        close(e.use_hours, 37.0 + 37.0 / 19.0);
        at_level(&mut s, 100, 15);
        close(e.use_hours - estimate(&s, end(&s)).unwrap().use_hours, 0.5);
    }
    #[test]
    fn sleep_counts_as_calendar_time_but_not_use() {
        let mut s = Vec::new();
        discharge(&mut s, 5);
        at_level(&mut s, 100, 1);
        let awake = estimate(&s, end(&s)).unwrap();
        let mut slept = s.clone();
        let half = slept.len() / 2;
        slept[half..].iter_mut().for_each(|s| s.at += 38 * 3600);
        let e = estimate(&slept, end(&slept)).unwrap();
        close(e.use_hours, awake.use_hours);
        close(awake.wall_hours.unwrap() / awake.use_hours, 1.0);
        close(e.wall_hours.unwrap() / e.use_hours, 2.0);
    }
    #[test]
    fn charging_keeps_the_learned_rate_and_is_not_learned_from() {
        let mut s = Vec::new();
        discharge(&mut s, 5);
        at_level(&mut s, 100, 1);
        let unplugged = estimate(&s, end(&s)).unwrap();
        s.pop();
        at_level(&mut s, 100, 60);
        let n = s.len();
        s[n - 60..].iter_mut().for_each(|s| s.charging = true);
        close(
            estimate(&s, end(&s)).unwrap().use_hours,
            unplugged.use_hours,
        );
    }
    /// 5% steps from 30%: 6 min each, but 42 min on the last one.
    fn charge(samples: &mut Vec<Sample>, up_to: u8) {
        let from = samples.len();
        for percent in (30..=up_to).step_by(5) {
            at_level(samples, percent, if percent == 95 { 21 } else { 3 });
        }
        samples[from..].iter_mut().for_each(|s| s.charging = true);
    }
    #[test]
    fn time_to_full_follows_earlier_charges() {
        let mut s = Vec::new();
        charge(&mut s, 60);
        // The first level is never whole, so 35-60% is learned: 25 points.
        assert!(time_to_full(&s, end(&s)).is_some());
        let mut s = Vec::new();
        charge(&mut s, 55);
        assert!(time_to_full(&s, end(&s)).is_none());
        let mut s = Vec::new();
        charge(&mut s, 100);
        assert_eq!(time_to_full(&s, end(&s)), Some(0.0));
        at_level(&mut s, 80, 1);
        assert!(time_to_full(&s, end(&s)).is_none()); // unplugged
        charge(&mut s, 80);
        // 4 of 6 minutes at 80% are over; then 85, 90 and the slow 95.
        close(time_to_full(&s, end(&s)).unwrap() * 60.0, 2.0 + 12.0 + 42.0);
        assert!(time_to_full(&s, end(&s) + MAX_GAP + 1).is_none());
    }
    #[test]
    fn a_level_change_while_quiet_is_not_learned() {
        let mut s = Vec::new();
        charge(&mut s, 100);
        at_level(&mut s, 80, 1);
        charge(&mut s, 50);
        let expected = time_to_full(&s, end(&s)).unwrap();
        // The first charge again, asleep for 8 h before reaching 100%.
        let mut quiet = s.clone();
        let full = quiet.iter().position(|s| s.percent == 100).unwrap();
        quiet[full..].iter_mut().for_each(|s| s.at += 8 * 3600);
        assert!(time_to_full(&quiet, end(&quiet)).unwrap() < expected);
    }
    #[test]
    fn needs_enough_discharge_and_a_fresh_reading() {
        assert!(estimate(&[], 0).is_none());
        let mut s = Vec::new();
        at_level(&mut s, 100, 600);
        assert!(estimate(&s, end(&s)).is_none());
        at_level(&mut s, 95, 30);
        at_level(&mut s, 90, 30);
        assert!(estimate(&s, end(&s)).is_none());
        let mut s = Vec::new();
        discharge(&mut s, 50);
        assert!(estimate(&s, end(&s)).is_some());
        assert!(estimate(&s, end(&s) + MAX_GAP + 1).is_none());
        assert!(estimate(&s, end(&s) - 1).is_none());
    }
    /// Replays a real history file: at every reading, predicts the time to 15%
    /// from earlier readings only and compares it with what happened.
    /// `PULSAR_HISTORY=battery.csv cargo test --release backtest -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a recorded history file"]
    fn backtest() {
        let path = std::env::var("PULSAR_HISTORY").expect("set PULSAR_HISTORY");
        let s = parse(&fs::read_to_string(path).unwrap(), now());
        let mut start = 0;
        for i in 1..s.len() {
            if s[i].charging || s[i].percent > s[i - 1].percent + GAUGE_NOISE {
                start = i;
            }
            if s[i].percent > 15 || s[i - 1].percent <= 15 || s[i].charging {
                continue;
            }
            let (mut n, mut shown, mut used, mut wall) = (0, 0, 0.0, 0.0);
            let mut awake = 0.0;
            for j in (start..i).rev() {
                let dt = s[j + 1].at - s[j].at;
                if dt <= MAX_GAP {
                    awake += dt as f64 / 3600.0;
                }
                if s[j].charging {
                    continue;
                }
                n += 1;
                let p = Profile::learn(&s[..=j]).unwrap();
                let Some(hours) = p.use_until(15) else {
                    continue;
                };
                shown += 1;
                used += (hours - awake).abs();
                let actual = (s[i].at - s[j].at) as f64 / 3600.0;
                wall += (hours * p.stretch().unwrap_or(1.0) - actual).abs();
            }
            println!(
                "{awake:.1} h of use: estimate shown for {shown}/{n} readings, \
                 mean error {:.1} h of use, {:.1} calendar h",
                used / shown.max(1) as f64,
                wall / shown.max(1) as f64
            );
        }
        let mut start = 0;
        for i in 1..s.len() {
            if !s[i].charging || s[i].at - s[i - 1].at > MAX_GAP {
                start = i + usize::from(!s[i].charging);
            }
            if s[i].percent < 100 || s[i - 1].percent == 100 || !s[i].charging || start >= i {
                continue;
            }
            let (mut shown, mut off) = (0, 0.0);
            for j in start..i {
                if let Some(hours) = time_to_full(&s[..=j], s[j].at) {
                    shown += 1;
                    off += (hours * 60.0 - (s[i].at - s[j].at) as f64 / 60.0).abs();
                }
            }
            println!(
                "charge from {}%, {} min: shown for {shown}/{}, mean error {:.1} min",
                s[start].percent,
                (s[i].at - s[start].at) / 60,
                i - start,
                off / shown.max(1) as f64
            );
        }
        let last = s.last().unwrap();
        println!("now: {last:?} {:?}", estimate(&s, last.at));
    }
    #[test]
    fn parser_rejects_corrupt_future_and_out_of_order_rows() {
        assert_eq!(parse("# header\n10000,90,0\n9900,89,0\n10001,101,0\n10002,80,x\n90000,70,0\n10003,85,1,\n10004,84,0,4012\n10005,83,0,41\n",11000),
            vec![Sample{at:10000,percent:90,charging:false,millivolts:None},
                 Sample{at:10003,percent:85,charging:true,millivolts:None},
                 Sample{at:10004,percent:84,charging:false,millivolts:Some(4012)}]);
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
            model: "X2 CrazyLight",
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
