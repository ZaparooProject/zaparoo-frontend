// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Profiles, paired clients and the global playtime limits. Two profiles to
// start with: an admin with PIN 1234 and a member without one; nobody is
// active. A switch card for verify-by-scan is the admin's. The kiosk lock
// is off; `MOCK_CORE_KIOSK=locked` (or `locked-fixed`, with profile
// switching off) starts it locked. `kiosk.unlock` with the admin's PIN
// opens it for five minutes, `kiosk.lock` closes it again, and both push
// `kiosk.state`. While it is locked, `run` of `**mock.kiosk.refused`
// (or `**mock.kiosk.download`) is refused the way Core refuses a launch.

use serde_json::{json, Value};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use crate::media_state::Notifier;
use crate::ui_events::rfc3339;

/// How long `kiosk.unlock` opens the lock, as `unlockDuration` says.
const UNLOCK_DURATION: Duration = Duration::from_mins(5);
/// Core's message for a launch the lock refuses; its category is `blocked`.
const LAUNCH_BLOCKED: &str = "launch blocked: the device is locked";

/// Core's `error.data.category` for a refusal the profiles side words.
pub fn error_category(message: &str) -> Option<&'static str> {
    (message == LAUNCH_BLOCKED).then_some("blocked")
}

/// The kiosk lock as the mock holds it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kiosk {
    Off,
    Locked { switching: bool },
    Unlocked { switching: bool, until: SystemTime },
}

struct Profile {
    id: String,
    name: String,
    role: String,
    pin: Option<String>,
    switch_id: String,
    limits_enabled: Option<bool>,
    daily: Option<String>,
    session: Option<String>,
}

struct State {
    profiles: Vec<Profile>,
    next_id: u32,
    active: Option<String>,
    clients: Vec<Value>,
    limits: Value,
    /// Extra time granted to the session, in minutes.
    extension: u32,
    /// The session limit is waived for the rest of the day.
    waived: bool,
    kiosk: Kiosk,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard: MutexGuard<'_, Option<State>> =
        STATE.lock().unwrap_or_else(PoisonError::into_inner);
    let state = guard.get_or_insert_with(seed);
    f(state)
}

/// The lock `MOCK_CORE_KIOSK` starts with.
fn kiosk_seed() -> Kiosk {
    match std::env::var("MOCK_CORE_KIOSK").as_deref() {
        Ok("locked") => Kiosk::Locked { switching: true },
        Ok("locked-fixed") => Kiosk::Locked { switching: false },
        _ => Kiosk::Off,
    }
}

/// `kiosk`, also the payload of `kiosk.state`. A temporary unlock past
/// its end reads as locked again.
fn kiosk_json(s: &mut State) -> Value {
    if let Kiosk::Unlocked { switching, until } = s.kiosk {
        if SystemTime::now() >= until {
            s.kiosk = Kiosk::Locked { switching };
        }
    }
    let seal = json!({"sealed": false, "unsealed": ["hostMenus"]});
    let (state, switching, until) = match s.kiosk {
        Kiosk::Off => return json!({"state": "off", "seal": seal}),
        Kiosk::Locked { switching } => ("locked", switching, None),
        Kiosk::Unlocked { switching, until } => ("unlocked", switching, Some(until)),
    };
    let mut out = json!({
        "state": state,
        "settings": {
            "preset": if switching { "family" } else { "public" },
            "deviceUnlock": true,
            "defaultContentMode": "allowed",
            "profileSwitching": switching,
            "extensionCard": switching,
            "downloads": "none",
            "idleReset": !switching,
            "idleTimeout": 600,
            "unlockDuration": UNLOCK_DURATION.as_secs()
        },
        "seal": seal
    });
    if let Some(until) = until {
        out["unlockUntil"] = json!(rfc3339(until));
    }
    out
}

/// `kiosk.unlock`: an admin's PIN opens the lock for `UNLOCK_DURATION`.
fn kiosk_unlock(params: &Value, notifier: &Notifier) -> Result<Value, String> {
    let state = with(|s| {
        let switching = match s.kiosk {
            Kiosk::Off => return Err("kiosk mode is off".to_string()),
            Kiosk::Locked { switching } | Kiosk::Unlocked { switching, .. } => switching,
        };
        let id = str_param(params, "profileId").ok_or("profileId is required")?;
        let p = s
            .profiles
            .iter()
            .find(|p| p.id == id && p.role == "admin")
            .ok_or("not an admin profile")?;
        if p.pin.is_none() {
            return Err("profile has no PIN".to_string());
        }
        check_pin(p, str_param(params, "pin"))?;
        s.kiosk = Kiosk::Unlocked {
            switching,
            until: SystemTime::now() + UNLOCK_DURATION,
        };
        Ok(kiosk_json(s))
    })?;
    notifier.send("kiosk.state", &state);
    Ok(state)
}

/// Whether the kiosk lock is on now.
pub fn kiosk_locked() -> bool {
    with(|s| kiosk_json(s)["state"] == "locked")
}

/// `kiosk.lock`: ends a temporary unlock early.
fn kiosk_lock(notifier: &Notifier) -> Value {
    let state = with(|s| {
        if let Kiosk::Unlocked { switching, .. } = s.kiosk {
            s.kiosk = Kiosk::Locked { switching };
        }
        kiosk_json(s)
    });
    notifier.send("kiosk.state", &state);
    state
}

/// `run` of a mock refusal script while the lock is closed: Core announces
/// `kiosk.launch.refused`, then fails the call as `blocked`. None for any
/// other script, or while the lock is open.
pub fn run_script(text: &str, notifier: &Notifier) -> Option<Result<Value, String>> {
    let reason = match text.trim() {
        "**mock.kiosk.refused" => "denied",
        "**mock.kiosk.download" => "download",
        _ => return None,
    };
    let (locked, profile_id) = with(|s| {
        let locked = kiosk_json(s)["state"] == "locked";
        (locked, s.active.clone().unwrap_or_default())
    });
    if !locked {
        return None;
    }
    notifier.send(
        "kiosk.launch.refused",
        &json!({
            "systemId": "SNES",
            "path": "/media/fat/games/SNES/Super Metroid.sfc",
            "profileId": profile_id,
            "reason": reason,
        }),
    );
    Some(Err(LAUNCH_BLOCKED.to_string()))
}

fn seed() -> State {
    State {
        profiles: vec![
            Profile {
                id: "1".into(),
                name: "Parent".into(),
                role: "admin".into(),
                pin: Some("1234".into()),
                switch_id: "sw-parent".into(),
                limits_enabled: None,
                daily: None,
                session: None,
            },
            Profile {
                id: "2".into(),
                name: "Sam".into(),
                role: "member".into(),
                pin: None,
                switch_id: "sw-sam".into(),
                limits_enabled: Some(true),
                daily: Some("2h".into()),
                session: None,
            },
        ],
        next_id: 3,
        active: None,
        clients: vec![
            json!({"clientId": "c1", "clientName": "Zaparoo App (Pixel 8)", "role": "admin", "createdAt": 1_775_000_000, "lastSeenAt": 1_777_000_000}),
            json!({"clientId": "c2", "clientName": "Living room tablet", "role": "member", "createdAt": 1_776_000_000, "lastSeenAt": 1_776_500_000}),
        ],
        limits: json!({"enabled": false, "daily": "3h", "session": "1h", "sessionReset": "20m", "warnings": ["5m", "1m"]}),
        extension: 0,
        waived: false,
        kiosk: kiosk_seed(),
    }
}

pub fn route(method: &str, params: &Value, notifier: &Notifier) -> Option<Result<Value, String>> {
    match method {
        "profiles" => Some(Ok(with(
            |s| json!({"profiles": s.profiles.iter().map(profile_json).collect::<Vec<_>>()}),
        ))),
        "profiles.active" => Some(Ok(with(active_json))),
        "profiles.switch" => Some(switch(params, notifier)),
        "profiles.verify" => Some(verify(params)),
        "profiles.verify.cancel" => Some(Ok(Value::Null)),
        "kiosk" => Some(Ok(with(kiosk_json))),
        "kiosk.unlock" => Some(kiosk_unlock(params, notifier)),
        "kiosk.lock" => Some(Ok(kiosk_lock(notifier))),
        "profiles.new" => Some(new(params)),
        "profiles.update" => Some(update(params)),
        "profiles.delete" => Some(delete(params, notifier)),
        "clients" => Some(Ok(with(|s| json!({"clients": s.clients})))),
        "clients.delete" => Some(clients_delete(params)),
        "settings.playtime.limits" => Some(Ok(with(|s| s.limits.clone()))),
        "playtime" => Some(Ok(with(playtime_json))),
        "playtime.extend" => Some(extend(params, notifier)),
        "settings.playtime.limits.update" => Some(Ok(with(|s| {
            if let (Some(limits), Some(update)) = (s.limits.as_object_mut(), params.as_object()) {
                for (k, v) in update {
                    limits.insert(k.clone(), v.clone());
                }
            }
            Value::Null
        }))),
        _ => None,
    }
}

fn profile_json(p: &Profile) -> Value {
    json!({
        "profileId": p.id,
        "name": p.name,
        "role": p.role,
        "switchId": p.switch_id,
        "hasPin": p.pin.is_some(),
        "limitsEnabled": p.limits_enabled,
        "dailyLimit": p.daily,
        "sessionLimit": p.session,
    })
}

fn identity(p: &Profile) -> Value {
    json!({"profileId": p.id, "name": p.name, "role": p.role, "hasPin": p.pin.is_some()})
}

fn active_json(s: &mut State) -> Value {
    s.active
        .as_ref()
        .and_then(|id| s.profiles.iter().find(|p| &p.id == id))
        .map_or(Value::Null, identity)
}

fn str_param<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str)
}

fn check_pin(p: &Profile, pin: Option<&str>) -> Result<(), String> {
    match (&p.pin, pin) {
        (None, _) => Ok(()),
        (Some(want), Some(got)) if want == got => Ok(()),
        _ => Err("incorrect PIN".into()),
    }
}

fn switch(params: &Value, notifier: &Notifier) -> Result<Value, String> {
    let active = with(|s| {
        match str_param(params, "profileId") {
            None => s.active = None,
            Some(id) => {
                let p = s
                    .profiles
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or("profile not found")?;
                // The profile's own switch card stands in for its PIN.
                if str_param(params, "switchId") != Some(p.switch_id.as_str()) {
                    check_pin(p, str_param(params, "pin"))?;
                }
                s.active = Some(id.to_string());
            }
        }
        Ok::<_, String>(active_json(s))
    })?;
    notifier.send("profiles.active", &json!({"profile": active}));
    if !active.is_null() {
        notifier.send(
            "profiles.data",
            &json!({"profileId": active["profileId"], "status": "applied", "reason": ""}),
        );
    }
    Ok(Value::Null)
}

fn verify(params: &Value) -> Result<Value, String> {
    with(|s| {
        if params.get("scan").and_then(Value::as_bool) == Some(true) {
            // The next token scanned is the admin's switch card.
            return s
                .profiles
                .iter()
                .find(|p| p.switch_id == "sw-parent")
                .map(identity)
                .ok_or_else(|| "not a switch card".to_string());
        }
        let id = str_param(params, "profileId").ok_or("profileId is required")?;
        let p = s
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or("profile not found")?;
        check_pin(p, str_param(params, "pin"))?;
        Ok(identity(p))
    })
}

fn new(params: &Value) -> Result<Value, String> {
    let name = str_param(params, "name")
        .filter(|n| !n.is_empty())
        .ok_or("name is required")?;
    Ok(with(|s| {
        let id = s.next_id.to_string();
        s.next_id += 1;
        let p = Profile {
            id: id.clone(),
            name: name.to_string(),
            role: str_param(params, "role").unwrap_or("member").to_string(),
            pin: str_param(params, "pin").map(str::to_string),
            switch_id: format!("sw-{id}"),
            limits_enabled: None,
            daily: None,
            session: None,
        };
        let out = profile_json(&p);
        s.profiles.push(p);
        out
    }))
}

fn update(params: &Value) -> Result<Value, String> {
    let id = str_param(params, "profileId").ok_or("profileId is required")?;
    with(|s| {
        let p = s
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or("profile not found")?;
        let flag = |k: &str| params.get(k).and_then(Value::as_bool) == Some(true);
        if flag("clearPin") {
            p.pin = None;
        }
        if flag("clearLimits") {
            p.limits_enabled = None;
            p.daily = None;
            p.session = None;
        }
        if flag("regenerateSwitchId") {
            p.switch_id = format!("{}-new", p.switch_id);
        }
        if let Some(v) = str_param(params, "name") {
            p.name = v.to_string();
        }
        if let Some(v) = str_param(params, "pin") {
            p.pin = Some(v.to_string());
        }
        if let Some(v) = str_param(params, "role") {
            p.role = v.to_string();
        }
        if let Some(v) = params.get("limitsEnabled").and_then(Value::as_bool) {
            p.limits_enabled = Some(v);
        }
        if let Some(v) = str_param(params, "dailyLimit") {
            p.daily = Some(v.to_string());
        }
        if let Some(v) = str_param(params, "sessionLimit") {
            p.session = Some(v.to_string());
        }
        Ok(Value::Null)
    })
}

fn delete(params: &Value, notifier: &Notifier) -> Result<Value, String> {
    let id = str_param(params, "profileId").ok_or("profileId is required")?;
    let was_active = with(|s| {
        let before = s.profiles.len();
        s.profiles.retain(|p| p.id != id);
        if s.profiles.len() == before {
            return Err("profile not found".to_string());
        }
        let was_active = s.active.as_deref() == Some(id);
        if was_active {
            s.active = None;
        }
        Ok(was_active)
    })?;
    if was_active {
        notifier.send("profiles.active", &json!({"profile": null}));
    }
    Ok(Value::Null)
}

fn clients_delete(params: &Value) -> Result<Value, String> {
    let id = str_param(params, "clientId").ok_or("clientId is required")?;
    with(|s| {
        let before = s.clients.len();
        s.clients.retain(|c| c["clientId"] != id);
        if s.clients.len() == before {
            return Err("client not found".to_string());
        }
        Ok(Value::Null)
    })
}

/// Whether limits apply: the active profile's own switch, else the
/// global one.
fn limits_on(s: &State) -> bool {
    s.active
        .as_ref()
        .and_then(|id| s.profiles.iter().find(|p| &p.id == id))
        .and_then(|p| p.limits_enabled)
        .unwrap_or_else(|| s.limits["enabled"].as_bool().unwrap_or(false))
}

/// `playtime`: a session in progress with fixed time left while limits
/// are on, plus whatever extra time was granted.
fn playtime_json(s: &mut State) -> Value {
    if !limits_on(s) {
        return json!({"state": "reset", "sessionActive": false, "limitsEnabled": false});
    }
    let mut out = json!({
        "state": "active",
        "sessionActive": false,
        "limitsEnabled": true,
        "dailyRemaining": "2h10m0s",
    });
    if s.waived {
        out["sessionExtendedUntil"] = json!("2026-04-30T00:00:00Z");
    } else {
        out["sessionRemaining"] = json!(format!("{}m30s", 41 + s.extension));
    }
    if s.extension > 0 {
        out["sessionExtension"] = json!(format!("{}m0s", s.extension));
    }
    out
}

/// `playtime.extend`: adds minutes or waives the session limit for the
/// day, refused while limits are off, and announced to every client.
fn extend(params: &Value, notifier: &Notifier) -> Result<Value, String> {
    let mode = params["mode"].as_str().unwrap_or_default().to_string();
    let minutes = params["duration"]
        .as_str()
        .and_then(|d| d.strip_suffix('m'))
        .and_then(|m| m.parse::<u32>().ok());
    let event = with(|s| {
        if !limits_on(s) {
            return Err("playtime limits are disabled".to_string());
        }
        match (mode.as_str(), minutes) {
            ("today", _) => {
                s.waived = true;
                Ok(json!({"mode": "today", "expires": "2026-04-30T00:00:00Z"}))
            }
            ("duration", Some(minutes)) => {
                s.extension += minutes;
                Ok(json!({
                    "mode": "duration",
                    "duration": format!("{minutes}m0s"),
                    "sessionExtension": format!("{}m0s", s.extension),
                }))
            }
            _ => Err(format!("invalid mode or duration: {mode}")),
        }
    })?;
    notifier.send("playtime.extended", &event);
    let mut reply = event;
    reply["replayed"] = json!(false);
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_checks_the_pin_and_returns_the_role() {
        assert!(verify(&json!({"profileId": "1", "pin": "0000"})).is_err());
        let ok = verify(&json!({"profileId": "1", "pin": "1234"}));
        assert_eq!(ok.ok().map(|v| v["role"].clone()), Some(json!("admin")));
        let scan = verify(&json!({"scan": true}));
        assert_eq!(scan.ok().map(|v| v["profileId"].clone()), Some(json!("1")));
    }

    #[test]
    fn kiosk_unlock_needs_an_admin_pin_and_lock_closes_it() {
        let (notifier, mut rx) = Notifier::channel();
        with(|s| s.kiosk = Kiosk::Locked { switching: true });
        assert!(kiosk_unlock(&json!({"profileId": "1", "pin": "0000"}), &notifier).is_err());
        assert!(kiosk_unlock(&json!({"profileId": "2", "pin": ""}), &notifier).is_err());
        let open = kiosk_unlock(&json!({"profileId": "1", "pin": "1234"}), &notifier);
        let open = open.unwrap_or_default();
        assert_eq!(open["state"], "unlocked");
        assert!(open["unlockUntil"].is_string());
        let pushed = rx.try_recv().unwrap_or_default();
        assert_eq!(pushed["method"], "kiosk.state");
        assert_eq!(pushed["params"]["state"], "unlocked");

        assert!(run_script("**mock.kiosk.refused", &notifier).is_none());
        let closed = kiosk_lock(&notifier);
        assert_eq!(closed["state"], "locked");
        assert_eq!(
            rx.try_recv().unwrap_or_default()["params"]["state"],
            "locked"
        );

        let refused = run_script("**mock.kiosk.refused", &notifier);
        assert_eq!(refused, Some(Err(LAUNCH_BLOCKED.to_string())));
        assert_eq!(error_category(LAUNCH_BLOCKED), Some("blocked"));
        let event = rx.try_recv().unwrap_or_default();
        assert_eq!(event["method"], "kiosk.launch.refused");
        assert_eq!(event["params"]["reason"], "denied");
        with(|s| s.kiosk = Kiosk::Off);
    }
}
