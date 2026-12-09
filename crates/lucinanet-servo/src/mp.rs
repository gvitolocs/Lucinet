//! Multi-process mode (CO-C083, WP-02 of docs/architecture/multiprocess-sandbox-plan.md).
//!
//! The cargo feature `mp` compiles Servo's `multiprocess` code in. It changes nothing by itself: a build with it and no
//! switch below runs one process, as before. Two switches pick what the engine does at run time:
//!
//! - `multiprocess`: every script event loop runs in a child process, the binary re-executed with `--content-process`.
//! - `force_ipc`: still one process, but every channel Servo makes is a real ipc-channel (the plan's stage 0 test).
//!
//! Each reads the environment first (`LUCINANET_MP`, `LUCINANET_FORCE_IPC`: `1` or `0`), then the profile's `prefs.json`
//! (`{"engine": {"multiprocess": true, "force_ipc": true}}`, a key the settings crate keeps as unknown), then is off.
//! No sandbox yet: the child is an ordinary process of the same user (WP-15).
//!
//! This file holds the decisions as plain functions so they test without the feature; only [`apply`] needs it.

/// Which of the two switches are on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    /// Event loops in child processes.
    pub multiprocess: bool,
    /// One process, real ipc channels.
    pub force_ipc: bool,
}

/// The token after `--content-process`, when that is how this process was started: exactly `<exe> --content-process <token>`,
/// the line `servo:components/constellation/sandboxing.rs` builds. Anything else is a browser start.
pub fn content_process_token(args: &[String]) -> Option<&str> {
    match args {
        [_, flag, token] if flag == "--content-process" => Some(token),
        _ => None,
    }
}

fn switch(env: Option<&str>) -> Option<bool> {
    match env?.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// What `prefs.json` says under `engine`. A file that is not a settings file, or a key of the wrong type, says nothing.
fn from_prefs(text: Option<&str>) -> (Option<bool>, Option<bool>) {
    let Some((settings, _)) =
        text.and_then(|text| lucinanet_settings::Settings::from_json(text).ok())
    else {
        return (None, None);
    };
    let section = settings.unknown.get("engine");
    let flag = |name: &str| {
        section
            .and_then(|section| section.get(name))
            .and_then(|value| value.as_bool())
    };
    (flag("multiprocess"), flag("force_ipc"))
}

/// The two switches from the environment values and the text of `prefs.json`. `multiprocess` wins: its channels are IPC
/// already, so `force_ipc` is then only a note of what was asked.
pub fn decide(env_mp: Option<&str>, env_force_ipc: Option<&str>, prefs: Option<&str>) -> Mode {
    let (pref_mp, pref_ipc) = from_prefs(prefs);
    Mode {
        multiprocess: switch(env_mp).or(pref_mp).unwrap_or(false),
        force_ipc: switch(env_force_ipc).or(pref_ipc).unwrap_or(false),
    }
}

/// [`decide`] from this process's environment and the profile's `prefs.json`.
#[cfg(feature = "mp")]
pub fn from_environment(profile: Option<&std::path::Path>) -> Mode {
    let prefs = profile.and_then(|dir| std::fs::read_to_string(dir.join("prefs.json")).ok());
    decide(
        std::env::var("LUCINANET_MP").ok().as_deref(),
        std::env::var("LUCINANET_FORCE_IPC").ok().as_deref(),
        prefs.as_deref(),
    )
}

/// Put the mode into the options the engine is built with.
#[cfg(feature = "mp")]
pub fn apply(opts: &mut servo::Opts, mode: Mode) {
    opts.multiprocess = mode.multiprocess;
    opts.force_ipc = mode.force_ipc;
    if mode != Mode::default() {
        eprintln!(
            "lucinanet: multiprocess={} force_ipc={}",
            mode.multiprocess, mode.force_ipc
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_child_line_is_recognised_exactly() {
        assert_eq!(
            content_process_token(&args(&["lucinanet", "--content-process", "tok"])),
            Some("tok")
        );
        assert_eq!(
            content_process_token(&args(&["lucinanet", "--content-process"])),
            None
        );
        assert_eq!(
            content_process_token(&args(&[
                "lucinanet",
                "https://a.example/",
                "--content-process",
                "t"
            ])),
            None
        );
        assert_eq!(
            content_process_token(&args(&["lucinanet", "--content-process", "t", "extra"])),
            None
        );
        assert_eq!(content_process_token(&args(&["lucinanet"])), None);
    }

    #[test]
    fn nothing_set_is_one_ordinary_process() {
        assert_eq!(decide(None, None, None), Mode::default());
        assert_eq!(
            decide(None, None, Some(r#"{"version":1}"#)),
            Mode::default()
        );
    }

    #[test]
    fn the_setting_turns_each_switch_on() {
        let prefs = r#"{"version":1,"engine":{"multiprocess":true,"force_ipc":true}}"#;
        assert_eq!(
            decide(None, None, Some(prefs)),
            Mode {
                multiprocess: true,
                force_ipc: true
            }
        );
        let only_ipc = r#"{"version":1,"engine":{"force_ipc":true}}"#;
        assert_eq!(
            decide(None, None, Some(only_ipc)),
            Mode {
                multiprocess: false,
                force_ipc: true
            }
        );
    }

    #[test]
    fn the_environment_beats_the_setting_both_ways() {
        let prefs = r#"{"version":1,"engine":{"multiprocess":true}}"#;
        assert!(!decide(Some("0"), None, Some(prefs)).multiprocess);
        assert!(decide(Some("1"), None, None).multiprocess);
        // Not `1` or `0` is not an answer, so the setting stands.
        assert!(decide(Some("yes"), None, Some(prefs)).multiprocess);
    }

    #[test]
    fn a_bad_file_or_a_mistyped_key_never_turns_anything_on() {
        assert_eq!(decide(None, None, Some("not json")), Mode::default());
        assert_eq!(
            decide(
                None,
                None,
                Some(r#"{"version":1,"engine":{"multiprocess":"yes"}}"#)
            ),
            Mode::default()
        );
        assert_eq!(
            decide(None, None, Some(r#"{"version":1,"engine":5}"#)),
            Mode::default()
        );
    }
}
