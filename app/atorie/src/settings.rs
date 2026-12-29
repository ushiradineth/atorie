//! `settings.json` in the per-user config folder: the access token, the config and presets.
//! Tracking state is deliberately not stored here.

use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

fn default_mic() -> String {
    "default".into()
}

pub const FILE_NAME: &str = "settings.json";
const BAD_FILE_NAME: &str = "settings.bad.json";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Settings {
    #[serde(default = "default_mic")]
    pub mic: String,
    #[serde(default)]
    pub profile: Option<crate::voice::Profile>,
    pub token: String,
    pub config: Config,
    pub presets: BTreeMap<String, Config>,
}

impl Settings {
    pub fn fresh() -> Settings {
        Settings {
            mic: default_mic(),
            profile: None,
            token: new_token(),
            config: Config::default(),
            presets: BTreeMap::new(),
        }
    }

    fn check(&self) -> Result<(), String> {
        if !valid_token(&self.token) {
            return Err("token is not 48 hex characters".into());
        }
        if !crate::voice::valid_mic(&self.mic) || self.profile.as_ref().is_some_and(|p| !p.valid())
        {
            return Err("invalid voice settings".into());
        }
        self.config.validate()?;
        for (name, preset) in &self.presets {
            check_preset_name(name)?;
            preset.validate()?;
        }
        Ok(())
    }

    /// Writes a temporary file and renames it over the real one, so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)
    }
}

/// Copies the settings from the folder used under the app's old name, Mope, into `dir`. Only while `dir`
/// has no settings file, so it happens once. The old folder is only read, so the old version still works.
/// Old settings that cannot be read or used are left alone; only a failed save stops startup.
pub fn import_old(old_dir: &Path, dir: &Path) -> Result<(), String> {
    let path = dir.join(FILE_NAME);
    // anything but a clear "not there" is left for `open` to report
    if !matches!(path.try_exists(), Ok(false)) {
        return Ok(());
    }
    let settings = match fs::read_to_string(old_dir.join(FILE_NAME)) {
        Ok(text) => parse(&text).ok(),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(_) => None,
    };
    match settings {
        Some(settings) => settings
            .save(&path)
            .map_err(|e| format!("could not save {}: {e}", path.display())),
        None => {
            eprintln!("the old Mope settings could not be used; starting fresh");
            Ok(())
        }
    }
}

/// Loads `dir/settings.json`. A file that cannot be parsed is kept as `settings.bad.json` and
/// defaults are used. Any other read error stops startup, so an unreadable file is never overwritten.
/// New settings are written at once, so the token survives the next launch and the OBS URL stays valid.
pub fn open(dir: &Path) -> Result<Settings, String> {
    let path = dir.join(FILE_NAME);
    let fresh = match fs::read_to_string(&path) {
        Ok(text) => match parse(&text) {
            Ok(settings) => return Ok(settings),
            Err(reason) => {
                eprintln!(
                    "settings.json could not be used ({reason}); keeping it as {BAD_FILE_NAME}"
                );
                if let Err(e) = fs::rename(&path, dir.join(BAD_FILE_NAME)) {
                    eprintln!("could not move the unreadable file aside: {e}");
                }
                Settings::fresh()
            }
        },
        Err(e) if e.kind() == ErrorKind::NotFound => Settings::fresh(),
        Err(e) => return Err(format!("could not read {}: {e}", path.display())),
    };
    fresh
        .save(&path)
        .map_err(|e| format!("could not save {}: {e}", path.display()))?;
    Ok(fresh)
}

fn parse(text: &str) -> Result<Settings, String> {
    // Serde errors can quote an invalid private value from the settings file.
    let settings: Settings =
        serde_json::from_str(text).map_err(|_| "invalid settings format".to_string())?;
    settings.check()?;
    Ok(settings)
}

pub fn check_preset_name(name: &str) -> Result<(), String> {
    let len = name.chars().count();
    if (1..=40).contains(&len) {
        Ok(())
    } else {
        Err("preset names must be 1 to 40 characters".into())
    }
}

fn valid_token(token: &str) -> bool {
    token.len() == 48 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

fn new_token() -> String {
    let mut bytes = [0u8; 24];
    rand::fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Wear;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("atorie-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn old_settings_upgrade_preserves_token_config_and_presets() {
        let dir = temp_dir("upgrade");
        let old = include_str!("../tests/fixtures/settings-v1.json");
        fs::write(dir.join(FILE_NAME), old).unwrap();
        let loaded = open(&dir).unwrap();
        let previous: serde_json::Value = serde_json::from_str(old).unwrap();
        assert_eq!(loaded.token, previous["token"].as_str().unwrap());
        let config = serde_json::to_value(&loaded.config).unwrap();
        for (key, value) in previous["config"].as_object().unwrap() {
            assert_eq!(&config[key], value);
        }
        let presets = serde_json::to_value(&loaded.presets).unwrap();
        for (key, value) in previous["presets"]["night"].as_object().unwrap() {
            assert_eq!(&presets["night"][key], value);
        }
        assert_eq!(loaded.config.voice_hold, 4.0);
        assert_eq!(loaded.presets["night"].voice_mouth, 1.0);
        assert_eq!(loaded.mic, "default");
        assert!(loaded.profile.is_none());
        loaded.save(&dir.join(FILE_NAME)).unwrap();
        let back = open(&dir).unwrap();
        assert_eq!(back.token, loaded.token);
        assert_eq!(back.config, loaded.config);
        assert_eq!(back.presets, loaded.presets);
        assert!(!dir.join(BAD_FILE_NAME).exists());
    }

    #[test]
    fn malformed_private_settings_do_not_enter_diagnostics() {
        let mut s = serde_json::to_value(Settings::fresh()).unwrap();
        s["profile"] = serde_json::json!("invented private text");
        assert_eq!(
            parse(&s.to_string()).unwrap_err(),
            "invalid settings format"
        );
    }

    #[test]
    fn fresh_token_is_48_hex_and_differs_each_time() {
        let a = new_token();
        let b = new_token();
        assert!(valid_token(&a));
        assert_ne!(a, b);
    }

    #[test]
    fn saved_settings_come_back_after_a_restart() {
        let dir = temp_dir("roundtrip");
        let mut s = Settings::fresh();
        s.config.wear = Wear::Hoodie;
        s.presets.insert("stream".into(), s.config.clone());
        s.save(&dir.join(FILE_NAME)).unwrap();

        let back = open(&dir).unwrap();
        assert_eq!(back.token, s.token);
        assert_eq!(back.config, s.config);
        assert!(back.presets.contains_key("stream"));
        assert!(!dir.join("settings.json.tmp").exists());
    }

    #[test]
    fn first_run_saves_the_token_so_the_obs_url_survives_a_restart() {
        let dir = temp_dir("first");
        let first = open(&dir).unwrap();
        assert!(dir.join(FILE_NAME).exists());
        assert_eq!(open(&dir).unwrap().token, first.token);
    }

    #[test]
    fn unreadable_file_is_kept_aside_and_defaults_are_used() {
        let dir = temp_dir("bad");
        fs::write(dir.join(FILE_NAME), "{ not json").unwrap();
        let s = open(&dir).unwrap();
        assert_eq!(s.config, Config::default());
        assert_eq!(
            fs::read_to_string(dir.join(BAD_FILE_NAME)).unwrap(),
            "{ not json"
        );
        // the replacement is written straight away and is valid
        assert!(parse(&fs::read_to_string(dir.join(FILE_NAME)).unwrap()).is_ok());
    }

    #[test]
    fn invalid_saved_value_counts_as_unreadable() {
        let dir = temp_dir("range");
        let mut s = Settings::fresh();
        s.config.slant = 99.0;
        fs::write(dir.join(FILE_NAME), serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(open(&dir).unwrap().config, Config::default());
        assert!(dir.join(BAD_FILE_NAME).exists());
    }

    /// An old settings folder beside a new one that does not exist yet.
    fn old_and_new(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let root = temp_dir(name);
        let old = root.join("mope");
        fs::create_dir_all(&old).unwrap();
        (old, root.join("atorie"))
    }

    /// Settings with nothing left at its default, so a lost field shows.
    fn used_settings() -> Settings {
        let mut s = Settings::fresh();
        s.mic = "mic-7".into();
        s.profile = Some(
            serde_json::from_value(serde_json::json!({
                "version": 1,
                "mouth": {"noise": -70, "lo": -42, "hi": -20,
                    "vowels": vec![vec![0.0; 12]; 5], "sd": vec![1.0; 12]},
                "emotion": {"mean": vec![0.0; 8], "sd": vec![1.0; 8]},
            }))
            .unwrap(),
        );
        s.config.wear = Wear::Hoodie;
        s.presets.insert("stream".into(), s.config.clone());
        s
    }

    #[test]
    fn existing_new_settings_are_used_and_the_old_ones_ignored() {
        for new_text in [
            serde_json::to_string(&Settings::fresh()).unwrap(),
            "{ not json".into(),
        ] {
            let (old, new) = old_and_new("import-new-exists");
            let before = used_settings();
            before.save(&old.join(FILE_NAME)).unwrap();
            fs::create_dir_all(&new).unwrap();
            fs::write(new.join(FILE_NAME), &new_text).unwrap();

            import_old(&old, &new).unwrap();
            assert_eq!(fs::read_to_string(new.join(FILE_NAME)).unwrap(), new_text);
            assert_ne!(open(&new).unwrap().token, before.token);
        }
    }

    #[test]
    fn old_settings_are_copied_once_and_left_as_they_were() {
        let (old, new) = old_and_new("import-valid");
        let before = used_settings();
        before.save(&old.join(FILE_NAME)).unwrap();
        let old_bytes = fs::read(old.join(FILE_NAME)).unwrap();

        import_old(&old, &new).unwrap();
        let after = open(&new).unwrap();
        assert_eq!(
            serde_json::to_value(&after).unwrap(),
            serde_json::to_value(&before).unwrap()
        );
        assert_eq!(fs::read(old.join(FILE_NAME)).unwrap(), old_bytes);

        // a later start keeps what the new folder has
        used_settings().save(&old.join(FILE_NAME)).unwrap();
        import_old(&old, &new).unwrap();
        assert_eq!(open(&new).unwrap().token, before.token);
    }

    #[test]
    fn invalid_old_settings_give_a_fresh_start_and_stay_untouched() {
        let mut out_of_range = used_settings();
        out_of_range.config.slant = 99.0;
        for old_text in [
            "{ not json".into(),
            serde_json::to_string(&out_of_range).unwrap(),
        ] {
            let (old, new) = old_and_new("import-invalid");
            fs::write(old.join(FILE_NAME), &old_text).unwrap();

            import_old(&old, &new).unwrap();
            assert!(!new.join(FILE_NAME).exists());
            assert_ne!(open(&new).unwrap().token, out_of_range.token);
            assert_eq!(fs::read_to_string(old.join(FILE_NAME)).unwrap(), old_text);
            assert!(!old.join(BAD_FILE_NAME).exists());
        }
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_old_settings_give_a_fresh_start_and_stay_untouched() {
        let (old, new) = old_and_new("import-unreadable");
        let before = used_settings();
        before.save(&old.join(FILE_NAME)).unwrap();
        let old_bytes = fs::read(old.join(FILE_NAME)).unwrap();
        set_mode(&old.join(FILE_NAME), 0o000);

        let imported = import_old(&old, &new);
        let opened = open(&new);
        set_mode(&old.join(FILE_NAME), 0o600);
        imported.unwrap();
        assert_ne!(opened.unwrap().token, before.token);
        assert_eq!(fs::read(old.join(FILE_NAME)).unwrap(), old_bytes);
    }

    #[test]
    fn without_old_settings_the_start_is_fresh() {
        let (old, new) = old_and_new("import-none");
        import_old(&old, &new).unwrap();
        assert!(!new.exists());
        assert!(valid_token(&open(&new).unwrap().token));
        assert!(!old.join(FILE_NAME).exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_new_folder_that_cannot_be_written_stops_startup() {
        let (old, new) = old_and_new("import-unwritable");
        used_settings().save(&old.join(FILE_NAME)).unwrap();
        fs::create_dir_all(&new).unwrap();
        set_mode(&new, 0o500);

        let imported = import_old(&old, &new);
        set_mode(&new, 0o700);
        let message = imported.unwrap_err();
        assert!(message.starts_with("could not save "), "{message}");
        assert!(!new.join(FILE_NAME).exists());
    }

    #[test]
    fn preset_name_length_is_checked_in_characters() {
        assert!(check_preset_name("").is_err());
        assert!(check_preset_name(&"a".repeat(40)).is_ok());
        assert!(check_preset_name(&"a".repeat(41)).is_err());
        assert!(check_preset_name(&"é".repeat(40)).is_ok());
    }
}
