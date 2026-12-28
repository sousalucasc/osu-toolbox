//! Which of the Trainer's values follow the speed, and which stay.

use crate::osu::beatmap_file::Difficulty;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Ar,
    Od,
    Cs,
    Hp,
}

impl Setting {
    pub const ALL: [Setting; 4] = [Setting::Ar, Setting::Od, Setting::Cs, Setting::Hp];

    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Setting::Ar => ("AR", "Approach rate"),
            Setting::Od => ("OD", "Accuracy required"),
            Setting::Cs => ("CS", "Circle size"),
            Setting::Hp => ("HP", "Health drain"),
        }
    }

    /// DT takes the AR and OD past 10.
    pub fn max(self) -> f32 {
        match self {
            Setting::Ar | Setting::Od => 11.0,
            Setting::Cs | Setting::Hp => 10.0,
        }
    }

    pub fn of(self, d: &Difficulty) -> f32 {
        match self {
            Setting::Ar => d.ar,
            Setting::Od => d.od,
            Setting::Cs => d.cs,
            Setting::Hp => d.hp,
        }
    }

    pub fn set(self, d: &mut Difficulty, value: f32) {
        match self {
            Setting::Ar => d.ar = value,
            Setting::Od => d.od = value,
            Setting::Cs => d.cs = value,
            Setting::Hp => d.hp = value,
        }
    }
}

/// Why a value is what it is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Lock {
    /// It follows the speed, or is the original's.
    #[default]
    Automatic,
    /// Changed by hand. It stays until another beatmap is chosen.
    Held,
    /// Stays on every beatmap, whole even where the mode shows less.
    Locked(f32),
}

/// One lock for each setting.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Locks([Lock; 4]);

impl Locks {
    pub fn of(&self, setting: Setting) -> Lock {
        self.0[setting as usize]
    }

    /// The values to show, when the ones that follow the speed are `automatic`.
    pub fn values(&self, shown: Difficulty, automatic: Difficulty, mode: u8) -> Difficulty {
        let mut values = shown;
        for setting in Setting::ALL {
            match self.of(setting) {
                Lock::Automatic => setting.set(&mut values, setting.of(&automatic)),
                Lock::Held => {}
                Lock::Locked(value) => setting.set(&mut values, value),
            }
        }
        values.limited(mode)
    }

    /// Another beatmap, to be shown with `start`, such as its own values.
    /// The ones that the speed would not give are held.
    pub fn choose(&mut self, start: Difficulty, automatic: Difficulty, mode: u8) -> Difficulty {
        for setting in Setting::ALL {
            if matches!(self.of(setting), Lock::Locked(_)) {
                continue;
            }
            if differs(setting.of(&start), setting.of(&automatic)) {
                self.put(setting, Lock::Held);
            } else {
                self.put(setting, Lock::Automatic);
            }
        }
        self.values(start, automatic, mode)
    }

    /// The lock was clicked while `shown` was the value.
    pub fn click(&mut self, setting: Setting, shown: f32) {
        match self.of(setting) {
            Lock::Locked(_) => self.put(setting, Lock::Automatic),
            Lock::Automatic | Lock::Held => self.put(setting, Lock::Locked(shown)),
        }
    }

    /// Back to following the speed.
    pub fn reset(&mut self, setting: Setting) {
        self.put(setting, Lock::Automatic);
    }

    /// The value was changed by hand, or by a preset.
    pub fn moved(&mut self, setting: Setting, value: f32) {
        match self.of(setting) {
            Lock::Locked(_) => self.put(setting, Lock::Locked(value)),
            Lock::Automatic | Lock::Held => self.put(setting, Lock::Held),
        }
    }

    /// Sets what a preset asks for. Returns what to show.
    pub fn preset(&mut self, shown: Difficulty, wanted: &[(Setting, f32)]) -> Difficulty {
        let mut values = shown;
        for &(setting, value) in wanted {
            if differs(value, setting.of(&shown)) {
                self.moved(setting, value);
                setting.set(&mut values, value);
            }
        }
        values
    }

    fn put(&mut self, setting: Setting, lock: Lock) {
        self.0[setting as usize] = lock;
    }
}

/// Whether two values would not look the same on a slider.
pub fn differs(a: f32, b: f32) -> bool {
    (a - b).abs() > 0.001
}

#[cfg(test)]
mod tests {
    use super::{Lock, Locks, Setting};
    use crate::osu::beatmap_file::Difficulty;

    const ORIGINAL: Difficulty = Difficulty {
        ar: 9.0,
        od: 8.0,
        cs: 4.0,
        hp: 5.0,
    };
    /// What a faster speed gives.
    const FASTER: Difficulty = Difficulty {
        ar: 9.7,
        od: 8.8,
        ..ORIGINAL
    };

    /// AR automatic, OD held at 7, CS locked at 3.
    fn one_of_each() -> (Locks, Difficulty) {
        let mut locks = Locks::default();
        locks.moved(Setting::Od, 7.0);
        locks.click(Setting::Cs, 3.0);
        let shown = Difficulty {
            od: 7.0,
            cs: 3.0,
            ..ORIGINAL
        };
        (locks, shown)
    }

    #[test]
    fn each_state_is_reached_its_own_way() {
        assert_eq!(Locks::default().of(Setting::Ar), Lock::Automatic);
        let (mut locks, _) = one_of_each();
        assert_eq!(locks.of(Setting::Od), Lock::Held);
        assert_eq!(locks.of(Setting::Cs), Lock::Locked(3.0));
        locks.click(Setting::Cs, 3.0);
        assert_eq!(locks.of(Setting::Cs), Lock::Automatic);
    }

    #[test]
    fn a_new_speed_moves_only_the_automatic_values() {
        let (locks, shown) = one_of_each();
        let values = locks.values(shown, FASTER, 0);
        assert_eq!(
            (values.ar, values.od, values.cs, values.hp),
            (9.7, 7.0, 3.0, 5.0)
        );
    }

    #[test]
    fn another_beatmap_keeps_only_the_locked_values() {
        let (mut locks, _) = one_of_each();
        let other = Difficulty {
            ar: 6.0,
            od: 6.0,
            cs: 6.0,
            hp: 6.0,
        };
        let values = locks.choose(other, other, 0);
        assert_eq!((values.ar, values.od, values.cs), (6.0, 6.0, 3.0));
        assert_eq!(locks.of(Setting::Od), Lock::Automatic);
        assert_eq!(locks.of(Setting::Cs), Lock::Locked(3.0));
    }

    #[test]
    fn a_value_the_speed_would_not_give_is_held() {
        let mut locks = Locks::default();
        let start = Difficulty { ar: 9.0, ..FASTER };
        assert_eq!(locks.choose(start, FASTER, 0), start);
        assert_eq!(locks.of(Setting::Ar), Lock::Held);
        assert_eq!(locks.of(Setting::Od), Lock::Automatic);
    }

    #[test]
    fn the_lock_keeps_the_value_shown_and_lets_go_of_it() {
        let (mut locks, shown) = one_of_each();
        locks.click(Setting::Ar, 9.0);
        locks.click(Setting::Od, 7.0);
        assert_eq!(locks.of(Setting::Ar), Lock::Locked(9.0));
        assert_eq!(locks.of(Setting::Od), Lock::Locked(7.0));
        locks.click(Setting::Od, 7.0);
        assert_eq!(locks.of(Setting::Od), Lock::Automatic);
        assert_eq!(locks.values(shown, FASTER, 0).od, 8.8);
    }

    #[test]
    fn reset_follows_the_speed_again() {
        let (mut locks, shown) = one_of_each();
        locks.reset(Setting::Od);
        assert_eq!(locks.of(Setting::Od), Lock::Automatic);
        assert_eq!(locks.values(shown, FASTER, 0).od, 8.8);
    }

    #[test]
    fn a_value_held_at_the_automatic_one_stays() {
        let mut locks = Locks::default();
        locks.moved(Setting::Ar, 9.0);
        assert_eq!(locks.values(ORIGINAL, FASTER, 0).ar, 9.0);
    }

    #[test]
    fn moving_a_locked_value_keeps_it_locked() {
        let (mut locks, _) = one_of_each();
        locks.moved(Setting::Cs, 2.0);
        assert_eq!(locks.of(Setting::Cs), Lock::Locked(2.0));
    }

    #[test]
    fn a_preset_holds_what_it_changes() {
        let (mut locks, shown) = one_of_each();
        let wanted = [(Setting::Ar, 9.0), (Setting::Od, 10.0), (Setting::Cs, 5.0)];
        let values = locks.preset(shown, &wanted);
        assert_eq!((values.ar, values.od, values.cs), (9.0, 10.0, 5.0));
        // AR was already there, so it goes on following the speed.
        assert_eq!(locks.of(Setting::Ar), Lock::Automatic);
        assert_eq!(locks.of(Setting::Od), Lock::Held);
        assert_eq!(locks.of(Setting::Cs), Lock::Locked(5.0));
    }

    #[test]
    fn mania_shows_less_of_a_locked_ar_and_gives_it_back() {
        let mut locks = Locks::default();
        locks.click(Setting::Ar, 10.6);
        assert_eq!(locks.choose(ORIGINAL, ORIGINAL, 3).ar, 10.0);
        assert_eq!(locks.choose(ORIGINAL, ORIGINAL, 0).ar, 10.6);
    }
}
