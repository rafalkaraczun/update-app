//! Power / network state and the service-window gate for automatic upgrades.
//! Unknown signals (e.g. desktop PC with no battery, no cost API on macOS) are
//! treated as "fine": the gate only blocks on a positive signal.

use crate::config::Schedule;
use crate::exec::{CommandRunner, CommandSpec};
use chrono::NaiveTime;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemState {
    pub on_battery: Option<bool>,
    pub metered: Option<bool>,
}

const WIN_SCRIPT: &str = "[void][Windows.Networking.Connectivity.NetworkInformation,Windows.Networking.Connectivity,ContentType=WindowsRuntime]; \
$p=[Windows.Networking.Connectivity.NetworkInformation]::GetInternetConnectionProfile(); $cost=$null; \
if($p){$cost=[string]$p.GetConnectionCost().NetworkCostType}; \
$b=Get-CimInstance Win32_Battery | Select-Object -First 1; $bs=$null; if($b){$bs=[int]$b.BatteryStatus}; \
[pscustomobject]@{battery=$bs;cost=$cost} | ConvertTo-Json -Compress";

#[derive(Deserialize)]
struct WinState {
    battery: Option<i32>,
    cost: Option<String>,
}

/// BatteryStatus 1 = discharging (on battery); other values mean mains power / charging.
pub fn parse_windows(json: &str) -> SystemState {
    match serde_json::from_str::<WinState>(json.trim()) {
        Ok(w) => SystemState {
            on_battery: w.battery.map(|b| b == 1),
            metered: w.cost.map(|c| matches!(c.as_str(), "Fixed" | "Variable")),
        },
        Err(_) => SystemState::default(),
    }
}

/// `pmset -g batt`: "Now drawing from 'Battery Power'" / "'AC Power'".
pub fn parse_pmset(out: &str) -> SystemState {
    let on_battery = if out.contains("'Battery Power'") {
        Some(true)
    } else if out.contains("'AC Power'") {
        Some(false)
    } else {
        None
    };
    SystemState { on_battery, metered: None }
}

pub fn detect(r: &dyn CommandRunner) -> SystemState {
    if cfg!(windows) {
        let o = r.run(&CommandSpec::new(
            "system",
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-Command", WIN_SCRIPT],
        ));
        if o.success() { parse_windows(&o.stdout) } else { SystemState::default() }
    } else {
        let o = r.run(&CommandSpec::new("system", "pmset", &["-g", "batt"]));
        if o.success() { parse_pmset(&o.stdout) } else { SystemState::default() }
    }
}

fn parse_hm(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

/// Is `now` inside [start, end)? Handles windows that cross midnight.
pub fn in_window(now: NaiveTime, start: NaiveTime, end: NaiveTime) -> bool {
    if start <= end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}

/// `Ok(())` when automatic upgrades may run now, otherwise the reason they may not.
pub fn auto_gate(s: &Schedule, now: NaiveTime, st: &SystemState) -> Result<(), String> {
    if !s.auto_upgrade {
        return Err("automatic upgrades are switched off".into());
    }
    if s.window_enabled {
        let (Some(a), Some(b)) = (parse_hm(&s.window_start), parse_hm(&s.window_end)) else {
            return Err("service window has an invalid time".into());
        };
        if !in_window(now, a, b) {
            return Err(format!("outside the service window {}-{}", s.window_start, s.window_end));
        }
    }
    if !s.allow_on_battery && st.on_battery == Some(true) {
        return Err("running on battery".into());
    }
    if !s.allow_metered && st.metered == Some(true) {
        return Err("metered connection".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    fn sched() -> Schedule {
        Schedule { auto_upgrade: true, window_enabled: true, window_start: "22:00".into(), window_end: "06:00".into(), ..Schedule::default() }
    }

    #[test]
    fn window_crossing_midnight() {
        assert!(in_window(t(23, 0), t(22, 0), t(6, 0)));
        assert!(in_window(t(5, 59), t(22, 0), t(6, 0)));
        assert!(!in_window(t(6, 0), t(22, 0), t(6, 0)));
        assert!(!in_window(t(12, 0), t(22, 0), t(6, 0)));
        assert!(in_window(t(3, 0), t(2, 0), t(5, 0)));
        assert!(!in_window(t(5, 0), t(2, 0), t(5, 0)));
    }

    #[test]
    fn gate_blocks_on_each_condition() {
        let ok = SystemState { on_battery: Some(false), metered: Some(false) };
        assert!(auto_gate(&sched(), t(23, 0), &ok).is_ok());
        assert!(auto_gate(&sched(), t(12, 0), &ok).unwrap_err().contains("window"));
        let bat = SystemState { on_battery: Some(true), metered: Some(false) };
        assert!(auto_gate(&sched(), t(23, 0), &bat).unwrap_err().contains("battery"));
        let met = SystemState { on_battery: Some(false), metered: Some(true) };
        assert!(auto_gate(&sched(), t(23, 0), &met).unwrap_err().contains("metered"));
        let mut off = sched();
        off.auto_upgrade = false;
        assert!(auto_gate(&off, t(23, 0), &ok).is_err());
    }

    #[test]
    fn overrides_and_unknown_signals() {
        let mut s = sched();
        s.allow_on_battery = true;
        s.allow_metered = true;
        let bad = SystemState { on_battery: Some(true), metered: Some(true) };
        assert!(auto_gate(&s, t(23, 0), &bad).is_ok());
        // Unknown signals never block.
        assert!(auto_gate(&sched(), t(23, 0), &SystemState::default()).is_ok());
        // No window configured: any time.
        let mut nw = sched();
        nw.window_enabled = false;
        assert!(auto_gate(&nw, t(12, 0), &SystemState::default()).is_ok());
    }

    #[test]
    fn parsers() {
        let s = parse_windows("{\"battery\":1,\"cost\":\"Variable\"}");
        assert_eq!(s, SystemState { on_battery: Some(true), metered: Some(true) });
        let s = parse_windows("{\"battery\":2,\"cost\":\"Unrestricted\"}");
        assert_eq!(s, SystemState { on_battery: Some(false), metered: Some(false) });
        let s = parse_windows("{\"battery\":null,\"cost\":null}");
        assert_eq!(s, SystemState::default());
        assert_eq!(parse_windows("garbage"), SystemState::default());
        assert_eq!(parse_pmset("Now drawing from 'Battery Power'\n").on_battery, Some(true));
        assert_eq!(parse_pmset("Now drawing from 'AC Power'\n").on_battery, Some(false));
    }
}
