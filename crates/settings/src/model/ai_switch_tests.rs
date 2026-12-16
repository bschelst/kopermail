// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn ai_is_on_by_default_also_in_an_old_file() {
    assert!(Agents::default().enabled);
    // a file from before the switch: no "enabled" in it
    let old: Settings =
        serde_json::from_str(r#"{"agents":{"panel":"right","panel_small":true}}"#).unwrap();
    assert!(old.agents.enabled);
    assert!(old.sanitized().agents.enabled);
    let off: Settings = serde_json::from_str(r#"{"agents":{"enabled":false}}"#).unwrap();
    assert!(!off.sanitized().agents.enabled);
}

// the old chat actions (answer-this, build-this) and old profile fields are
// not known anymore: the file still loads and they are gone after a save
#[test]
fn old_agent_actions_are_dropped_on_load() {
    let old = r#"{"agents":{
            "actions":[{"id":"answer-this","label":"Answer this"},{"id":"build-this"}],
            "default_action":"answer-this",
            "profiles":[{"id":"helper-host","name":"My helper","environment":"Host",
                "command":"helper -p","open_session_command":""}],
            "chosen":"helper-host"}}"#;
    let s: Settings = serde_json::from_str(old).unwrap();
    let s = s.sanitized();
    assert_eq!(s.agents.chosen.as_deref(), Some("helper-host"));
    assert_eq!(s.agents.profiles.len(), 1);
    let saved = serde_json::to_string(&s).unwrap();
    assert!(!saved.contains("answer-this") && !saved.contains("build-this"));
    assert!(!saved.contains("open_session_command") && !saved.contains("environment"));
}
