#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub millivolts: Option<u16>,
    pub model: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Low,
    Critical,
    Full,
}

// Remember warnings across sleep/disconnect. Reset only on charging or recovery.
#[derive(Default)]
pub struct Reminders {
    low: bool,
    critical: bool,
    /// Seen charging below 100%, so reaching 100% is news.
    filling: bool,
    /// Already announced; the gauge may dip and return while on the cable.
    full: bool,
}

impl Reminders {
    pub fn observe(&mut self, reading: Option<Battery>) -> Option<Notice> {
        let b = reading?;
        if b.charging {
            self.low = false;
            self.critical = false;
            if b.percent < 100 {
                self.filling = true;
            } else if self.filling && !self.full {
                self.full = true;
                return Some(Notice::Full);
            }
            return None;
        }
        self.filling = false;
        self.full = false;
        if b.percent > 25 {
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

/// Pulsar CrazyLight-family models (CID 87) by MID, from the cMouse V1.31 catalog
/// as transcribed by darthsoup/PulsarBattery. Index 0 is MID 1.
const MODELS: [&str; 125] = [
    "X2 CrazyLight",
    "X2 CrazyLight",
    "X2 CrazyLight",
    "X2 CrazyLight",
    "X2 CrazyLight",
    "X2 CrazyLight",
    "TenZ",
    "TenZ",
    "X2 CrazyLight",
    "X2 CrazyLight",
    "X VSPO! Aizawa Ema",
    "X2 CrazyLight T1 Red",
    "X2 CrazyLight T1 Black",
    "X2 CrazyLight PRX",
    "X2 CrazyLight Boardzy",
    "X2 CrazyLight Randomfrankp",
    "Xlite CrazyLight Black",
    "Xlite CrazyLight White",
    "X3 CrazyLight Black",
    "X3 CrazyLight White",
    "X3 LHD CrazyLight Black",
    "X3 LHD CrazyLight White",
    "X2H CrazyLight Black",
    "X2H CrazyLight White",
    "X2N CrazyLight Black",
    "X2N CrazyLight White",
    "X2 CrazyLight Medium",
    "X2 Mini By You XS-1",
    "X2H CrazyLight Medium",
    "X2H Mini By You XS-1",
    "X2A Medium By You XS-1",
    "X2A Mini By You XS-1",
    "Xlite Mini By You XS-1",
    "Xlite CrazyLight Medium",
    "Xlite Large By You XS-1",
    "Lab X2F",
    "TenZ Signature Edition",
    "JV-X",
    "Susanto-X",
    "TenZ Signature Edition",
    "X2 CrazyLight 5th Anniversary",
    "X2 CrazyLight Desert",
    "X2 CrazyLight Forest",
    "X2 CrazyLight Ocean",
    "X VSPO! Asumi Sena",
    "X VSPO! Hanabusa Lisa",
    "X VSPO! Ichinose Uruha",
    "X VSPO! Kaga Sumire",
    "X VSPO! Kisaragi Ren",
    "X VSPO! Kogara Toto",
    "X VSPO! Komori Met",
    "X VSPO! Kurumi Noah",
    "X VSPO! Kaga Nazuna",
    "X VSPO! Nekota Tsuna",
    "X VSPO! Kaminari Qpi",
    "X VSPO! Sendo Yuuhi",
    "X VSPO! Shinomiya Runa",
    "X VSPO! Shiranami Ramune",
    "X VSPO! Tachibana Hinano",
    "X VSPO! Tosaki Mimi",
    "X VSPO! Tsumugi Kokage",
    "X VSPO! Yakumo Beni",
    "X VSPO! Yano Kuromu",
    "X VSPO! Yumeno Akari",
    "X VSPO! Amayumi Moka",
    "X VSPO! Choya Hanabi",
    "X2F 5th By You XS-1",
    "ZywOo Chosen Mouse Gen.2",
    "ZywOo Chosen Mouse Gen.2",
    "X2 CrazyLight Medium White",
    "Xlite CrazyLight Medium White",
    "X3 CrazyLight Medium Black",
    "X3 CrazyLight Medium White",
    "X3 LHD CrazyLight Medium Black",
    "X3 LHD CrazyLight Medium White",
    "X2H CrazyLight Medium White",
    "X2N CrazyLight Medium Black",
    "X2N CrazyLight Medium White",
    "X2 CrazyLight The Finals Red",
    "X2 CrazyLight The Finals Black",
    "X2 CrazyLight Medium Bruce Lee",
    "X2 CrazyLight Bruce Lee",
    "X2 CrazyLight Medium PRX Gold",
    "X2 CrazyLight Pikachu Medium",
    "X2 CrazyLight Pikachu Mini",
    "X2 CrazyLight Pokemon FF Med",
    "X2 CrazyLight Blue Archive",
    "X2 CrazyLight Blue Archive",
    "X2 CrazyLight Blue Archive",
    "X2 CrazyLight Blue Archive",
    "eS FS1 Medium",
    "BUZZ-X",
    "STA-X",
    "CARPE-X",
    "X2 CrazyLight Mewtwo FF Mini",
    "X2 CrazyLight PRX Gold Mini",
    "X2H CrazyLight Badseed Mini",
    "X2H CrazyLight Badseed Medium",
    "JINGGG-X",
    "ZywOo Chosen Mouse Gen.2",
    "Feinmann F01 Noctua",
    "X3 CrazyLight Mini Desert",
    "X3 CrazyLight Medium Desert",
    "X3 LHD CrazyLight Med Desert",
    "X2N CrazyLight Mini Ocean",
    "X2N CrazyLight Medium Ocean",
    "TenZ 2.0 Mini Misty Blue",
    "CrazyLight LA-2 Jet Black",
    "X2 CrazyLight Medium Forest",
    "TenZ Signature 2.0 Mini",
    "X5",
    "Susanto-X 2.0 Large Black",
    "X2F CrazyLight",
    "JV-X 2.0",
    "CrazyLight LA-2 Uyuni White",
    "Xlite CrazyLight Rock Mini",
    "X2H CrazyLight Volcano Mini",
    "Xlite CrazyLight Rock Medium",
    "X2H CrazyLight Volcano Medium",
    "Susanto-X 2.0 Large Jungle",
    "X4",
    "TenZ Signature 2.0 Medium",
    "TenZ 2.0 Medium Misty Blue",
    "Susanto-X 2.0 Medium Jungle",
    "Susanto-X 2.0 Medium Black",
];

/// Model name for a matching identity reply, or None for another mouse family.
pub fn identify(frame: &[u8]) -> Option<&'static str> {
    if !valid(frame, 1)
        || frame[2] != 0
        || frame[6] != frame[10]
        || frame[7] != frame[11]
        || frame[10] != 87
    {
        return None;
    }
    MODELS.get((frame[11] as usize).checked_sub(1)?).copied()
}

pub fn battery(frame: &[u8], model: &'static str) -> Option<Battery> {
    if !valid(frame, 4) || frame[2] != 0 || frame[6] > 100 || (frame[6] == 0 && frame[7] == 0) {
        return None;
    }
    let mv = u16::from_be_bytes([frame[8], frame[9]]);
    Some(Battery {
        percent: frame[6],
        charging: frame[7] != 0,
        millivolts: (1001..6000).contains(&mv).then_some(mv),
        model,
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
            model: "X2 CrazyLight",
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
            battery(&f, "X2 CrazyLight"),
            Some(Battery {
                percent: 100,
                charging: false,
                millivolts: Some(4168),
                model: "X2 CrazyLight",
            })
        );
    }
    #[test]
    fn rejects_corruption_wrong_commands_and_impossible_percent() {
        let mut f = frame(50, false);
        f[6] = 51;
        assert!(battery(&f, "X2 CrazyLight").is_none());
        assert!(battery(&request(3), "X2 CrazyLight").is_none());
        assert!(battery(&frame(101, false), "X2 CrazyLight").is_none());
        assert!(battery(&[0; 16], "X2 CrazyLight").is_none());
    }
    #[test]
    fn offline_zero_is_not_a_dead_battery() {
        assert!(battery(&frame(0, false), "X2 CrazyLight").is_none());
        assert_eq!(
            battery(&frame(0, true), "X2 CrazyLight").unwrap().percent,
            0
        );
    }
    #[test]
    fn identity_maps_model_ids_and_rejects_other_families() {
        let id = |cid: u8, mid: u8| {
            let mut f = request(1);
            (f[6], f[7], f[10], f[11]) = (cid, mid, cid, mid);
            f[16] = 0x55u8.wrapping_sub(f[..16].iter().fold(0u8, |a, x| a.wrapping_add(*x)));
            identify(&f)
        };
        assert_eq!(id(87, 4), Some("X2 CrazyLight"));
        assert_eq!(id(87, 17), Some("Xlite CrazyLight Black"));
        assert_eq!(id(87, 125), Some("Susanto-X 2.0 Medium Black"));
        assert_eq!(id(87, 0), None);
        assert_eq!(id(87, 126), None);
        assert_eq!(id(86, 4), None);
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
    fn full_is_announced_once_per_charge() {
        let mut r = Reminders::default();
        // Plugged in, or app started, when already full: nothing to say.
        assert_eq!(r.observe(Some(sample(100, true))), None);
        assert_eq!(r.observe(Some(sample(95, false))), None);
        assert_eq!(r.observe(Some(sample(95, true))), None);
        assert_eq!(r.observe(None), None); // quiet while charging
        assert_eq!(r.observe(Some(sample(100, true))), Some(Notice::Full));
        assert_eq!(r.observe(Some(sample(100, true))), None);
        assert_eq!(r.observe(Some(sample(95, true))), None);
        assert_eq!(r.observe(Some(sample(100, true))), None);
        // Unplugged early, then full on battery: not a finished charge.
        r.observe(Some(sample(95, false)));
        r.observe(Some(sample(95, true)));
        assert_eq!(r.observe(Some(sample(100, false))), None);
        r.observe(Some(sample(95, true)));
        assert_eq!(r.observe(Some(sample(100, true))), Some(Notice::Full));
    }
    #[test]
    #[should_panic]
    fn cannot_construct_settings_write() {
        request(7);
    }
}
