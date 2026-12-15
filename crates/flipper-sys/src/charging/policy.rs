// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Flipper FZCO

//! What to ask the USB-C source for, from what the charger measures.

/// One reading of the charger.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub vbus_mv: i32,
    pub ibus_ma: i32,
    /// At the charger's battery pin.
    pub vbat_mv: i32,
    pub iindpm: bool,
    pub vindpm: bool,
    /// Current the contract offers, 0 if unknown.
    pub source_ma: i32,
    /// The charger's programmed input current limit, 0 if unknown.
    pub charger_limit_ma: i32,
}

impl Sample {
    /// What the battery, the system and the losses take together.
    pub fn pin_mw(&self) -> i32 {
        (self.vbus_mv as i64 * self.ibus_ma as i64 / 1000) as i32
    }

    fn input_limited(&self) -> bool {
        self.iindpm || self.vindpm
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Input over battery voltage, just past the buck-boost transition.
    pub headroom_mv: i32,
    /// The charger's own input current ceiling, short of a lower limit set on it.
    pub ilim_max_ma: i32,
    /// Where the charger really regulates its input current, against its setting.
    pub ilim_accuracy_permille: i32,
    /// Input current to aim for, against the lower of the source and charger limits.
    pub ibus_margin_permille: i32,
    /// Raises the target while the input limits charging, per second.
    pub limit_step_mv: i32,
    pub limit_decay_mv: i32,
    pub limit_bias_max_mv: i32,
    /// Velocity-form PI gains: integral per second on the input voltage error,
    /// proportional on the drop from the request to the input, which moves
    /// with the load but not with the request.
    pub kp: f64,
    pub ki: f64,
    /// The most of the error one step may correct, to approach without overshoot,
    /// save the first, which covers the drop measured on the contract taken over.
    pub max_step_gain: f64,
    pub deadband_mv: i32,
    pub min_interval_ms: u64,
    pub grid_mv: i32,
    /// Margin a lower fixed supply that carries less must leave before stepping
    /// down to it.
    pub fixed_down_margin_permille: i32,
    pub fixed_up_hold_ms: u64,
    /// Before stepping down to a supply that carries less.
    pub fixed_down_hold_ms: u64,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            headroom_mv: 700,
            ilim_max_ma: 3300,
            ilim_accuracy_permille: 940,
            ibus_margin_permille: 900,
            limit_step_mv: 100,
            limit_decay_mv: 20,
            limit_bias_max_mv: 3000,
            kp: 0.5,
            ki: 0.35,
            max_step_gain: 0.7,
            deadband_mv: 60,
            min_interval_ms: 2000,
            grid_mv: 20,
            fixed_down_margin_permille: 850,
            fixed_up_hold_ms: 10_000,
            fixed_down_hold_ms: 60_000,
        }
    }
}

impl Tuning {
    /// Input current to aim for with a source offering `offer_ma`.
    pub fn ibus_target_ma(&self, s: &Sample, offer_ma: i32) -> i32 {
        // The charger follows the contract in use up to its own ceiling: a lower
        // limit than the contract's was set on it for a reason, and holds.
        let charger = if s.charger_limit_ma > 0 && s.charger_limit_ma < s.source_ma {
            s.charger_limit_ma
        } else {
            self.ilim_max_ma
        };
        let limit = offer_ma.min(charger * self.ilim_accuracy_permille / 1000);
        limit.max(0) * self.ibus_margin_permille / 1000
    }

    /// The lowest voltage at which an offer of `offer_ma` carries the input power.
    fn carrying_mv(&self, s: &Sample, offer_ma: i32) -> Option<i32> {
        let ibus = self.ibus_target_ma(s, offer_ma);
        (ibus > 0).then(|| (s.pin_mw() as i64 * 1000 / ibus as i64) as i32)
    }

    /// Least loss: just above the battery, unless that needs too much current
    /// from every APDO in `apdos`.
    pub fn target_mv(&self, s: &Sample, apdos: &[Apdo]) -> i32 {
        let floor = self.floor_mv(s);
        apdos
            .iter()
            .filter_map(|a| {
                let mv = floor.max(a.min_mv).max(self.carrying_mv(s, a.max_ma)?);
                (mv <= a.max_mv).then_some(mv)
            })
            .min()
            .or_else(|| {
                apdos
                    .iter()
                    .max_by_key(|a| a.max_mv as i64 * self.ibus_target_ma(s, a.max_ma) as i64)
                    .map(|a| a.max_mv)
            })
            .unwrap_or(floor)
    }

    /// Below this the charger leaves buck mode.
    fn floor_mv(&self, s: &Sample) -> i32 {
        s.vbat_mv + self.headroom_mv
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Apdo {
    pub min_mv: i32,
    pub max_mv: i32,
    pub max_ma: i32,
}

/// The PPS voltage request, adjusted once per sample.
#[derive(Clone, Debug)]
pub struct Pps {
    t: Tuning,
    /// The previous drop from the request to the input.
    drop_mv: Option<f64>,
    limit_bias_mv: f64,
    requested_mv: Option<i32>,
    requested_at_ms: u64,
    updated_at_ms: Option<u64>,
}

impl Pps {
    pub fn new(t: Tuning) -> Self {
        Self {
            t,
            drop_mv: None,
            limit_bias_mv: 0.0,
            requested_mv: None,
            requested_at_ms: 0,
            updated_at_ms: None,
        }
    }

    /// The request in effect, as the port reports it.
    pub fn set_requested(&mut self, mv: i32, now_ms: u64) {
        self.requested_mv = Some(mv);
        self.requested_at_ms = now_ms;
    }

    pub fn requested_mv(&self) -> Option<i32> {
        self.requested_mv
    }

    /// A new voltage to request, or None to stay. Moves the request by the PI
    /// increment on the input voltage error, as often as a request may go out.
    pub fn step(&mut self, s: &Sample, apdos: &[Apdo], now_ms: u64) -> Option<i32> {
        let t = self.t;
        let min_mv = apdos.iter().map(|a| a.min_mv).min()?;
        let max_mv = apdos.iter().map(|a| a.max_mv).max()?;
        if self.requested_mv.is_some()
            && now_ms.saturating_sub(self.requested_at_ms) < t.min_interval_ms
        {
            return None;
        }
        let dt = self
            .updated_at_ms
            .map_or(1.0, |at| now_ms.saturating_sub(at) as f64 / 1000.0)
            .max(0.001);
        self.updated_at_ms = Some(now_ms);

        self.limit_bias_mv = if s.input_limited() {
            (self.limit_bias_mv + t.limit_step_mv as f64 * dt).min(t.limit_bias_max_mv as f64)
        } else {
            (self.limit_bias_mv - t.limit_decay_mv as f64 * dt).max(0.0)
        };
        let target = t.target_mv(s, apdos) + self.limit_bias_mv.round() as i32;

        let requested = self.requested_mv?;
        let vbus = s.vbus_mv as f64;
        let drop = requested as f64 - vbus;
        let last_drop = self.drop_mv.replace(drop);
        let error = target as f64 - vbus;
        if error.abs() < t.deadband_mv as f64 {
            return None;
        }
        let gain = if last_drop.is_none() { 1.0 } else { (t.ki * dt).min(t.max_step_gain) };
        let delta = gain * error + t.kp * (drop - last_drop.unwrap_or(drop));
        let raw = requested as f64 + delta;
        let wanted = quantize(raw.round() as i32, t.grid_mv).clamp(min_mv, max_mv);
        if wanted == requested {
            return None;
        }
        self.requested_mv = Some(wanted);
        self.requested_at_ms = now_ms;
        Some(wanted)
    }
}

fn quantize(mv: i32, grid: i32) -> i32 {
    (mv + grid / 2).div_euclid(grid) * grid
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pdo {
    pub mv: i32,
    pub ma: i32,
}

impl Pdo {
    fn usable_mw(self, s: &Sample, t: &Tuning) -> i32 {
        (self.mv as i64 * t.ibus_target_ma(s, self.ma) as i64 / 1000) as i32
    }
}

/// The lowest fixed supply above the floor that covers the need, else the
/// strongest above the floor, else the highest.
pub fn choose_fixed(pdos: &[Pdo], s: &Sample, need_mw: i32, t: &Tuning) -> Option<Pdo> {
    let floor = t.floor_mv(s);
    let mut above: Vec<Pdo> = pdos.iter().copied().filter(|p| p.mv >= floor).collect();
    above.sort_by_key(|p| p.mv);
    above
        .iter()
        .find(|p| p.usable_mw(s, t) >= need_mw)
        .or_else(|| above.iter().max_by_key(|p| (p.usable_mw(s, t), -p.mv)))
        .copied()
        .or_else(|| pdos.iter().copied().max_by_key(|p| p.mv))
}

/// Steps between fixed supplies with hysteresis.
#[derive(Clone, Debug)]
pub struct Fixed {
    t: Tuning,
    current: Option<Pdo>,
    pending: Option<(Pdo, u64)>,
}

impl Fixed {
    pub fn new(t: Tuning) -> Self {
        Self { t, current: None, pending: None }
    }

    /// The supply in effect, as the port reports it.
    pub fn set_current(&mut self, pdo: Option<Pdo>) {
        self.current = pdo;
    }

    /// A supply to move to, or None to stay.
    pub fn step(&mut self, pdos: &[Pdo], s: &Sample, now_ms: u64) -> Option<Pdo> {
        let t = self.t;
        let Some(current) = self.current else {
            self.current = choose_fixed(pdos, s, s.pin_mw(), &t);
            return self.current;
        };
        // Measured power understates the need while the input limits charging.
        let need = if s.input_limited() {
            s.pin_mw().max(current.usable_mw(s, &t) + 1)
        } else {
            s.pin_mw()
        };
        let mut wanted = choose_fixed(pdos, s, need, &t)?;
        // Only a supply that carries less than this one risks the load.
        let weaker = wanted.usable_mw(s, &t) < current.usable_mw(s, &t);
        let tight = (wanted.usable_mw(s, &t) as i64 * t.fixed_down_margin_permille as i64 / 1000)
            < need as i64;
        if wanted.mv < current.mv && weaker && tight {
            wanted = current;
        }
        if wanted == current {
            self.pending = None;
            return None;
        }
        let hold = if wanted.mv < current.mv && weaker {
            t.fixed_down_hold_ms
        } else {
            t.fixed_up_hold_ms
        };
        match self.pending {
            Some((p, since)) if p == wanted => {
                if now_ms.saturating_sub(since) < hold {
                    return None;
                }
                self.pending = None;
                self.current = Some(wanted);
                Some(wanted)
            }
            _ => {
                self.pending = Some((wanted, now_ms));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Source, cable and charger.
    struct Plant {
        vbat_mv: i32,
        ichg_ma: i32,
        psys_mw: i32,
        cable_mohm: i32,
        source_offset_mv: i32,
        apdos: Vec<Apdo>,
        /// Where the charger really regulates at its 3.3A maximum.
        ilim_ma: i32,
    }

    /// As the desk charger offers them while sharing its power.
    const SHARED: [Apdo; 3] = [
        Apdo { min_mv: 5000, max_mv: 11000, max_ma: 5000 },
        Apdo { min_mv: 5000, max_mv: 16000, max_ma: 3000 },
        Apdo { min_mv: 4500, max_mv: 20000, max_ma: 2250 },
    ];

    impl Plant {
        fn new() -> Self {
            Self {
                vbat_mv: 8200,
                ichg_ma: 3100,
                psys_mw: 3000,
                cable_mohm: 100,
                source_offset_mv: 36,
                apdos: vec![APDO],
                ilim_ma: 3100,
            }
        }

        /// The current limit of the APDO a request lands on, as TCPM picks it.
        fn source_ma(&self, request_mv: i32) -> i32 {
            self.apdos
                .iter()
                .filter(|a| (a.min_mv..=a.max_mv).contains(&request_mv))
                .map(|a| a.max_ma)
                .max()
                .unwrap_or(0)
        }

        /// Least just above the transition, more in it and in boost, rising in buck.
        fn loss_mw(&self, vbus_mv: i32, pbat_mw: i32) -> i32 {
            let over = vbus_mv - self.vbat_mv;
            let shape = if over < -500 {
                600 + (-over - 500) / 3
            } else if over < 500 {
                600
            } else {
                (over - 800).abs() / 4
            };
            pbat_mw / 40 + shape
        }

        fn sample(&self, request_mv: i32) -> Sample {
            self.run(request_mv).0
        }

        /// The sample at a request, and the battery current it settles at.
        fn run(&self, request_mv: i32) -> (Sample, i32) {
            let source = request_mv - self.source_offset_mv;
            let source_ma = self.source_ma(request_mv);
            let ilim = self.ilim_ma.min(source_ma);
            let mut ibat = self.ichg_ma;
            let mut ibus = 0;
            let mut vbus = source;
            let mut limited = false;
            for _ in 0..50 {
                vbus = source - ibus * self.cable_mohm / 1000;
                let pbat = self.vbat_mv * ibat / 1000;
                let pin = pbat + self.psys_mw + self.loss_mw(vbus, pbat);
                ibus = pin * 1000 / vbus;
                if ibus > ilim {
                    limited = true;
                    ibus = ilim;
                    ibat = (ibat - 20).max(0);
                }
            }
            let s = Sample {
                vbus_mv: vbus,
                ibus_ma: ibus,
                vbat_mv: self.vbat_mv,
                iindpm: limited,
                vindpm: false,
                source_ma,
                // The driver follows the contract up to the charger's maximum.
                charger_limit_ma: source_ma.min(3300),
            };
            (s, ibat)
        }
    }

    const APDO: Apdo = Apdo { min_mv: 5000, max_mv: 11000, max_ma: 5000 };

    /// The last sample, the last request and how many requests went out.
    fn run(plant: &Plant, pps: &mut Pps, start_mv: i32, secs: u64) -> (Sample, i32, usize) {
        let mut request = start_mv;
        pps.set_requested(request, 0);
        let mut changes = 0;
        let mut s = plant.sample(request);
        for second in 1..=secs {
            s = plant.sample(request);
            if let Some(mv) = pps.step(&s, &plant.apdos, second * 1000) {
                request = mv;
                changes += 1;
            }
        }
        (s, request, changes)
    }

    #[test]
    fn light_charging_sits_just_above_the_battery() {
        let mut plant = Plant::new();
        plant.ichg_ma = 1000;
        let mut pps = Pps::new(Tuning::default());
        let (s, _, _) = run(&plant, &mut pps, 9000, 120);
        let over = s.vbus_mv - s.vbat_mv;
        assert!((600..=800).contains(&over), "{over} mV over the battery: {s:?}");
        assert!(!s.iindpm);
    }

    #[test]
    fn full_power_raises_the_voltage_off_the_input_limit() {
        let plant = Plant::new();
        let mut pps = Pps::new(Tuning::default());
        let (s, request, _) = run(&plant, &mut pps, 8800, 180);
        assert!(!s.iindpm, "still input limited: {s:?}");
        assert!(s.ibus_ma <= 2950, "{s:?}");
        assert_eq!(plant.run(request).1, 3100, "{s:?}");
    }

    #[test]
    fn a_weaker_source_gets_a_higher_voltage() {
        let mut plant = Plant::new();
        plant.apdos = vec![Apdo { max_ma: 2000, ..APDO }];
        plant.ichg_ma = 1500;
        let mut pps = Pps::new(Tuning::default());
        let (s, _, _) = run(&plant, &mut pps, 9000, 240);
        assert!(!s.iindpm, "{s:?}");
        assert!(s.ibus_ma <= 1850, "{s:?}");
    }

    #[test]
    fn a_far_start_settles_at_once_without_ringing() {
        for ichg_ma in [900, 1240, 2600] {
            let mut plant = Plant::new();
            plant.ichg_ma = ichg_ma;
            plant.vbat_mv = 8100;
            plant.apdos = vec![Apdo { min_mv: 4500, max_mv: 20000, max_ma: 3000 }];
            let mut pps = Pps::new(Tuning::default());
            let mut request = 20000;
            pps.set_requested(request, 0);
            let mut steps = Vec::new();
            // Slow ticks first, as right after PPS comes up.
            let times = [3000, 6000, 9000].into_iter().chain((10..=130).map(|s| s * 1000));
            for ms in times {
                let s = plant.sample(request);
                if let Some(mv) = pps.step(&s, &plant.apdos, ms) {
                    steps.push(mv - request);
                    request = mv;
                }
            }
            let s = plant.sample(request);
            let target = Tuning::default().target_mv(&s, &plant.apdos);
            assert!((s.vbus_mv - target).abs() <= 80, "{} vs {target}", s.vbus_mv);
            assert!(steps.len() <= 4, "{ichg_ma} mA: {steps:?}");
            let reversals = steps.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
            assert!(reversals <= 1, "{ichg_ma} mA rings: {steps:?}");
        }
    }

    #[test]
    fn a_weak_apdo_is_left_for_a_stronger_one_at_a_lower_voltage() {
        let mut plant = Plant::new();
        plant.apdos = SHARED.to_vec();
        let mut pps = Pps::new(Tuning::default());
        let (s, request, _) = run(&plant, &mut pps, 20000, 120);
        assert!(request <= 11000, "{request} mV, beyond the 5A APDO: {s:?}");
        assert!(!s.iindpm, "{s:?}");
        assert_eq!(plant.run(request).1, plant.ichg_ma, "{s:?}");
    }

    #[test]
    fn a_settled_loop_stops_asking() {
        let mut plant = Plant::new();
        plant.ichg_ma = 1500;
        let mut pps = Pps::new(Tuning::default());
        let (_, request, _) = run(&plant, &mut pps, 9000, 120);
        let (_, _, changes) = run(&plant, &mut pps, request, 120);
        assert!(changes <= 1, "{changes} requests once settled");
    }

    #[test]
    fn requests_stay_inside_the_apdo() {
        let mut plant = Plant::new();
        plant.vbat_mv = 8600;
        plant.cable_mohm = 600;
        let mut pps = Pps::new(Tuning::default());
        let mut request = 9000;
        pps.set_requested(request, 0);
        for second in 1..=300 {
            let s = plant.sample(request);
            if let Some(mv) = pps.step(&s, &plant.apdos, second * 1000) {
                assert!((APDO.min_mv..=APDO.max_mv).contains(&mv));
                assert_eq!(mv % 20, 0);
                request = mv;
            }
        }
        assert_eq!(request, APDO.max_mv);
    }

    fn sample(vbat_mv: i32, pin_mw: i32) -> Sample {
        Sample {
            vbus_mv: 9000,
            ibus_ma: pin_mw * 1000 / 9000,
            vbat_mv,
            charger_limit_ma: 3300,
            ..Default::default()
        }
    }

    const PDOS: [Pdo; 5] = [
        Pdo { mv: 5000, ma: 3000 },
        Pdo { mv: 9000, ma: 3000 },
        Pdo { mv: 12000, ma: 3000 },
        Pdo { mv: 15000, ma: 3000 },
        Pdo { mv: 20000, ma: 3250 },
    ];

    #[test]
    fn the_lowest_fixed_supply_above_the_battery_that_covers_the_need() {
        let t = Tuning::default();
        let pick = |vbat, need| choose_fixed(&PDOS, &sample(vbat, need), need, &t).unwrap().mv;
        assert_eq!(pick(8000, 15_000), 9000);
        assert_eq!(pick(8000, 30_000), 12000);
        assert_eq!(pick(7000, 2_000), 9000);
        assert_eq!(pick(8400, 5_000), 12000);
        assert_eq!(pick(8000, 90_000), 20000);
    }

    #[test]
    fn a_5v_only_source_is_still_used() {
        let t = Tuning::default();
        let only = [Pdo { mv: 5000, ma: 3000 }];
        assert_eq!(choose_fixed(&only, &sample(8000, 20_000), 20_000, &t).unwrap().mv, 5000);
    }

    #[test]
    fn fixed_steps_wait_and_keep_a_margin_going_down() {
        let t = Tuning::default();
        let mut fixed = Fixed::new(t);
        fixed.set_current(Some(PDOS[2]));
        // Fits 9V, but not with the margin.
        let s = sample(8000, 22_000);
        for ms in (0..200_000).step_by(1000) {
            assert_eq!(fixed.step(&PDOS, &s, ms), None);
        }
        let s = sample(8000, 16_000);
        let mut moved = None;
        for ms in (200_000..300_000).step_by(1000) {
            if let Some(p) = fixed.step(&PDOS, &s, ms) {
                moved = Some((p, ms));
                break;
            }
        }
        let (p, ms) = moved.expect("stepped down");
        assert_eq!(p.mv, 9000);
        assert!(ms - 200_000 >= t.fixed_down_hold_ms);
    }

    #[test]
    fn an_input_limited_fixed_supply_steps_up() {
        let t = Tuning::default();
        let mut fixed = Fixed::new(t);
        fixed.set_current(Some(PDOS[1]));
        let mut s = sample(8000, 23_000);
        s.iindpm = true;
        let mut moved = None;
        for ms in (0..60_000).step_by(1000) {
            if let Some(p) = fixed.step(&PDOS, &s, ms) {
                moved = Some(p);
                break;
            }
        }
        assert_eq!(moved.map(|p| p.mv), Some(12000));
    }

    #[test]
    fn a_constant_power_source_steps_down_without_a_margin() {
        // As another Flipper offers its 27W set.
        let pdos = [
            Pdo { mv: 5000, ma: 3000 },
            Pdo { mv: 9000, ma: 3000 },
            Pdo { mv: 12000, ma: 2250 },
            Pdo { mv: 15000, ma: 1800 },
            Pdo { mv: 20000, ma: 1350 },
        ];
        let t = Tuning::default();
        let mut fixed = Fixed::new(t);
        fixed.set_current(Some(pdos[4]));
        // Within 15% of what any of them carries.
        let s = sample(8100, 22_600);
        let mut moved = None;
        for ms in (0..60_000).step_by(1000) {
            if let Some(p) = fixed.step(&pdos, &s, ms) {
                moved = Some((p, ms));
                break;
            }
        }
        let (p, ms) = moved.expect("stepped down");
        assert_eq!(p.mv, 9000);
        assert!(ms < t.fixed_down_hold_ms, "{ms} ms");
    }
}
