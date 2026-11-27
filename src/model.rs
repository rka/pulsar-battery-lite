#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub millivolts: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Low,
    Critical,
}

// Remember warnings across sleep/disconnect. Reset only on charging or recovery.
#[derive(Default)]
pub struct Reminders {
    low: bool,
    critical: bool,
}

impl Reminders {
    pub fn observe(&mut self, reading: Option<Battery>) -> Option<Notice> {
        let b = reading?;
        if b.charging || b.percent > 25 {
            self.low = false;
            self.critical = false;
            return None;
        }
        if b.percent <= 5 && !self.critical {
            self.low = true;
            self.critical = true;
            return Some(Notice::Critical);
        }
        if b.percent <= 20 && !self.low {
            self.low = true;
            return Some(Notice::Low);
        }
        None
    }
}

pub fn request(cmd: u8) -> [u8; 17] {
    assert!(
        matches!(cmd, 1 | 3 | 4),
        "Only identity, reachability and battery queries are allowed"
    );
    let mut frame = [0u8; 17];
    frame[0] = 8;
    frame[1] = cmd;
    if cmd == 1 {
        frame[5] = 8;
    } // Zero challenge, no configuration writes.
    frame[16] = 0x55u8.wrapping_sub(frame[..16].iter().fold(0u8, |a, x| a.wrapping_add(*x)));
    frame
}

pub fn valid(frame: &[u8], cmd: u8) -> bool {
    frame.len() == 17
        && matches!(frame[0], 8 | 9)
        && frame[1] == cmd
        && frame.iter().fold(0u8, |a, x| a.wrapping_add(*x)) == 0x55
}

pub fn is_x2cl(frame: &[u8]) -> bool {
    valid(frame, 1)
        && frame[2] == 0
        && frame[6] == frame[10]
        && frame[7] == frame[11]
        && frame[10] == 87
        && (1..=6).contains(&frame[11])
}

pub fn battery(frame: &[u8]) -> Option<Battery> {
    if !valid(frame, 4) || frame[2] != 0 || frame[6] > 100 || (frame[6] == 0 && frame[7] == 0) {
        return None;
    }
    let mv = u16::from_be_bytes([frame[8], frame[9]]);
    Some(Battery {
        percent: frame[6],
        charging: frame[7] != 0,
        millivolts: (1001..6000).contains(&mv).then_some(mv),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(p: u8, charging: bool) -> Battery {
        Battery {
            percent: p,
            charging,
            millivolts: None,
        }
    }
    fn frame(p: u8, charging: bool) -> [u8; 17] {
        let mut f = request(4);
        f[6] = p;
        f[7] = u8::from(charging);
        f[8] = 0x10;
        f[9] = 0x48;
        f[16] = 0x55u8.wrapping_sub(f[..16].iter().fold(0u8, |a, x| a.wrapping_add(*x)));
        f
    }
    #[test]
    fn reads_captured_hardware_frame() {
        let f = [8, 4, 0, 0, 0, 2, 100, 0, 16, 72, 0, 0, 0, 0, 0, 0, 139];
        assert_eq!(
            battery(&f),
            Some(Battery {
                percent: 100,
                charging: false,
                millivolts: Some(4168)
            })
        );
    }
    #[test]
    fn rejects_corruption_wrong_commands_and_impossible_percent() {
        let mut f = frame(50, false);
        f[6] = 51;
        assert!(battery(&f).is_none());
        assert!(battery(&request(3)).is_none());
        assert!(battery(&frame(101, false)).is_none());
        assert!(battery(&[0; 16]).is_none());
    }
    #[test]
    fn offline_zero_is_not_a_dead_battery() {
        assert!(battery(&frame(0, false)).is_none());
        assert_eq!(battery(&frame(0, true)).unwrap().percent, 0);
    }
    #[test]
    fn shared_receiver_must_identify_the_right_mouse() {
        let mut f = request(1);
        f[6] = 87;
        f[7] = 4;
        f[10] = 87;
        f[11] = 4;
        f[16] = 0x55u8.wrapping_sub(f[..16].iter().fold(0u8, |a, x| a.wrapping_add(*x)));
        assert!(is_x2cl(&f));
        f[11] = 7;
        assert!(!is_x2cl(&f));
    }
    #[test]
    fn reminders_do_not_repeat_or_fire_on_sleep() {
        let mut r = Reminders::default();
        assert_eq!(r.observe(Some(sample(20, false))), Some(Notice::Low));
        assert_eq!(r.observe(None), None);
        assert_eq!(r.observe(Some(sample(19, false))), None);
        assert_eq!(r.observe(Some(sample(5, false))), Some(Notice::Critical));
        assert_eq!(r.observe(Some(sample(4, false))), None);
    }
    #[test]
    fn charging_rearms_but_hysteresis_prevents_noise() {
        let mut r = Reminders::default();
        r.observe(Some(sample(20, false)));
        r.observe(Some(sample(22, false)));
        assert_eq!(r.observe(Some(sample(20, false))), None);
        r.observe(Some(sample(20, true)));
        assert_eq!(r.observe(Some(sample(20, false))), Some(Notice::Low));
        r.observe(Some(sample(26, false)));
        assert_eq!(r.observe(Some(sample(20, false))), Some(Notice::Low));
    }
    #[test]
    #[should_panic]
    fn cannot_construct_settings_write() {
        request(7);
    }
}
