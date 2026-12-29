use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::{error, fmt, fs, io};

use serde::Deserialize;
use serde::de::{self, MapAccess, Visitor};
use serde_path_to_error::Segment;

use crate::Env;

/// The profiles of one config file, checked and with `extends` applied.
#[derive(Debug, Clone, Default)]
pub struct Config {
    profiles: BTreeMap<String, Profile>,
}

impl Config {
    /// Read the config file at `path`.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Read`] when the file cannot be read, which includes a
    /// missing file, and [`ConfigError::Invalid`] when its content is rejected.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        fs::read_to_string(path)
            .map_err(|source| ConfigError::Read {
                path: path.to_path_buf(),
                source,
            })?
            .parse()
    }

    /// Every profile by name, in name order.
    #[must_use]
    pub fn profiles(&self) -> &BTreeMap<String, Profile> {
        &self.profiles
    }
}

/// Parse the text of a config file. Empty text is a config without profiles.
impl FromStr for Config {
    type Err = ConfigError;

    fn from_str(text: &str) -> Result<Self, ConfigError> {
        parse_profiles(text)
            .map(|profiles| Self { profiles })
            .map_err(ConfigError::Invalid)
    }
}

/// Why there is no usable config.
#[derive(Debug)]
#[non_exhaustive]
pub enum ConfigError {
    /// The environment sets neither `XDG_CONFIG_HOME` nor `HOME`.
    NoLocation,
    /// The file cannot be read. A missing file has the kind
    /// [`NotFound`](io::ErrorKind::NotFound).
    Read {
        /// The file.
        path: PathBuf,
        /// What the system reported.
        source: io::Error,
    },
    /// The content is not a valid config. The text says what is wrong, and can
    /// quote the rejected value.
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLocation => f.write_str(
                "cannot determine config location: neither XDG_CONFIG_HOME nor HOME is set",
            ),
            Self::Read { path, source } if source.kind() == io::ErrorKind::NotFound => {
                write!(f, "no config found at {}", path.display())
            }
            Self::Read { path, source } => {
                write!(f, "cannot read config at {}: {source}", path.display())
            }
            Self::Invalid(reason) => write!(f, "invalid config: {reason}"),
        }
    }
}

impl error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Read { source, .. } => Some(source),
            Self::NoLocation | Self::Invalid(_) => None,
        }
    }
}

/// One way to launch an agent, with everything it inherits filled in.
///
/// `Debug` prints the names in `env` and leaves out their values, which can be
/// secrets.
#[derive(Clone)]
#[non_exhaustive]
pub struct Profile {
    /// The binary to launch, as the config writes it.
    pub command: String,
    /// Arguments for the command.
    pub args: Vec<String>,
    /// Variables the profile sets.
    pub env: BTreeMap<String, String>,
    /// Launch with only the caller's `PATH` and the variables in `env`.
    pub clean: bool,
    /// A free-form label for the agent this profile runs.
    pub agent_type: Option<String>,
    /// The profile this one inherits from.
    pub extends: Option<String>,
}

impl fmt::Debug for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Profile")
            .field("command", &self.command)
            .field("args", &self.args)
            .field("env", &self.env.keys().collect::<BTreeSet<_>>())
            .field("clean", &self.clean)
            .field("agent_type", &self.agent_type)
            .field("extends", &self.extends)
            .finish()
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawProfile {
    #[serde(deserialize_with = "written")]
    command: Option<String>,
    #[serde(deserialize_with = "written")]
    args: Option<Vec<String>>,
    #[serde(deserialize_with = "written")]
    append_args: Option<Vec<String>>,
    #[serde(deserialize_with = "variables")]
    env: Option<BTreeMap<String, String>>,
    #[serde(deserialize_with = "written")]
    clean: Option<bool>,
    #[serde(deserialize_with = "written")]
    agent_type: Option<String>,
    #[serde(deserialize_with = "written")]
    extends: Option<String>,
}

// serde reads a key without a value as `None`, the same as an absent key.
// Reading the inner type makes such a key a type error.
fn written<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

const EQUALS_IN_NAME_ERROR: &str = "a variable name cannot contain '=', write `NAME: value`";

fn variables<'de, D>(deserializer: D) -> Result<Option<BTreeMap<String, String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct VariablesVisitor;

    impl<'de> Visitor<'de> for VariablesVisitor {
        type Value = BTreeMap<String, String>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a map of variable names to values")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut variables = BTreeMap::new();
            while let Some((VariableName(name), value)) = map.next_entry()? {
                variables.insert(name, value);
            }
            Ok(variables)
        }
    }

    deserializer.deserialize_map(VariablesVisitor).map(Some)
}

struct VariableName(String);

impl<'de> Deserialize<'de> for VariableName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NameVisitor;

        impl Visitor<'_> for NameVisitor {
            type Value = VariableName;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a variable name")
            }

            fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
                if name.contains('=') {
                    return Err(E::custom(EQUALS_IN_NAME_ERROR));
                }
                Ok(VariableName(name.to_string()))
            }
        }

        deserializer.deserialize_str(NameVisitor)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default, deserialize_with = "deserialize_profiles")]
    profiles: BTreeMap<String, RawProfile>,
}

fn format_yaml_error(err: serde_path_to_error::Error<yaml_serde::Error>) -> String {
    let mut segments = err.path().iter();
    let Some(Segment::Map { key }) = segments.next() else {
        return err.into_inner().to_string();
    };
    if key != "profiles" {
        return err.into_inner().to_string();
    }
    let Some(Segment::Map { key: profile }) = segments.next() else {
        return err.into_inner().to_string();
    };
    let Some(Segment::Map { key }) = segments.next() else {
        return err.into_inner().to_string();
    };
    if key != "env" {
        return err.into_inner().to_string();
    }

    let location = match err.inner().location() {
        Some(loc) => format!(" at line {} column {}", loc.line(), loc.column()),
        None => String::new(),
    };

    match segments.next() {
        Some(Segment::Map { key: var }) if var.contains('=') => {
            format!("profiles.{profile}.env: {EQUALS_IN_NAME_ERROR}{location}")
        }
        Some(Segment::Map { key: var }) => {
            format!("profiles.{profile}.env.{var}: env values must be scalar values{location}")
        }
        _ => {
            format!(
                "profiles.{profile}.env: env must be a map of variable names to scalar values{location}"
            )
        }
    }
}

fn parse_profiles(text: &str) -> Result<BTreeMap<String, Profile>, String> {
    // YAML reads empty text as null, which does not deserialize into a struct.
    if text.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let raw: RawConfig = serde_path_to_error::deserialize(yaml_serde::Deserializer::from_str(text))
        .map_err(format_yaml_error)?;
    for name in raw.profiles.keys() {
        validate_profile_name(name)?;
    }
    raw.profiles
        .iter()
        .map(|(name, profile)| Ok((name.clone(), resolve_profile(name, profile, &raw.profiles)?)))
        .collect()
}

fn resolve_profile(
    name: &str,
    child: &RawProfile,
    profiles: &BTreeMap<String, RawProfile>,
) -> Result<Profile, String> {
    if child.args.is_some() && child.append_args.is_some() {
        return Err(format!(
            "profile '{name}' declares both args and append_args"
        ));
    }

    if child.append_args.is_some() && child.extends.is_none() {
        return Err(format!(
            "profile '{name}' declares append_args but does not extend a profile"
        ));
    }

    let parent = match child.extends.as_deref() {
        None => None,
        Some(parent_name) => Some((parent_name, lookup_parent(name, parent_name, profiles)?)),
    };

    let command = match (child.command.as_deref(), parent) {
        (Some(command), _) => {
            validate_command(name, command)?;
            command.to_string()
        }
        (None, Some((parent_name, parent))) => {
            let command = parent
                .command
                .as_deref()
                .ok_or_else(|| missing_command(parent_name))?;
            validate_command(parent_name, command)?;
            command.to_string()
        }
        (None, None) => return Err(missing_command(name)),
    };

    let inherited = parent.map(|(_, parent)| parent);

    let mut args = child
        .args
        .clone()
        .or_else(|| inherited.and_then(|parent| parent.args.clone()))
        .unwrap_or_default();

    if let Some(append_args) = &child.append_args {
        args.extend(append_args.iter().cloned());
    }

    let mut env = inherited
        .and_then(|parent| parent.env.clone())
        .unwrap_or_default();
    env.extend(child.env.clone().unwrap_or_default());

    let clean = child
        .clean
        .or_else(|| inherited.and_then(|parent| parent.clean))
        .unwrap_or(false);

    let agent_type = child
        .agent_type
        .clone()
        .or_else(|| inherited.and_then(|parent| parent.agent_type.clone()));

    Ok(Profile {
        command,
        args,
        env,
        clean,
        agent_type,
        extends: child.extends.clone(),
    })
}

fn lookup_parent<'p>(
    name: &str,
    parent_name: &str,
    profiles: &'p BTreeMap<String, RawProfile>,
) -> Result<&'p RawProfile, String> {
    if parent_name == name {
        return Err(format!("profile '{name}' extends itself"));
    }
    let parent = profiles
        .get(parent_name)
        .ok_or_else(|| format!("profile '{name}' extends unknown profile '{parent_name}'"))?;
    if let Some(grandparent) = parent.extends.as_deref() {
        return Err(format!(
            "profile '{name}' extends '{parent_name}', \
             which itself extends '{grandparent}'. One level only, a parent may not have extends."
        ));
    }
    Ok(parent)
}

fn missing_command(name: &str) -> String {
    format!("profile '{name}' is missing a command and does not extend a profile")
}

fn validate_command(name: &str, command: &str) -> Result<(), String> {
    if command.trim().is_empty() {
        return Err(format!("profile '{name}' has a blank command"));
    }
    if command.contains(['\n', '\r']) {
        return Err(format!(
            "profile '{name}' has a command containing a line break"
        ));
    }
    Ok(())
}

fn validate_profile_name(name: &str) -> Result<(), String> {
    if name.starts_with('-') {
        return Err(format!("profile name '{name}' must not start with '-'"));
    }
    let ok = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "profile name '{name}' must match [A-Za-z0-9_-]+ (letters, digits, dash, underscore)"
        ))
    }
}

// serde's map deserializer keeps the last value of a repeated key.
fn deserialize_profiles<'de, D>(deserializer: D) -> Result<BTreeMap<String, RawProfile>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct ProfilesVisitor;

    impl<'de> Visitor<'de> for ProfilesVisitor {
        type Value = BTreeMap<String, RawProfile>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a map of profile names to profiles")
        }

        // YAML reads `profiles:` without a value as null.
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(BTreeMap::new())
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut profiles = BTreeMap::new();
            while let Some((name, profile)) = map.next_entry::<String, RawProfile>()? {
                if profiles.contains_key(&name) {
                    return Err(de::Error::custom(format!(
                        "duplicate profile name '{name}'"
                    )));
                }
                profiles.insert(name, profile);
            }
            Ok(profiles)
        }
    }

    deserializer.deserialize_map(ProfilesVisitor)
}

/// The config file for a caller whose environment is `env`:
/// `$XDG_CONFIG_HOME/agent-wrapper/config.yaml`, or the same path under
/// `$HOME/.config`.
///
/// # Errors
///
/// [`ConfigError::NoLocation`] when `env` sets neither variable.
pub fn config_path(env: &Env) -> Result<PathBuf, ConfigError> {
    let set = |name: &str| env.get(OsStr::new(name)).filter(|value| !value.is_empty());
    // The XDG spec says to ignore an empty or relative XDG_CONFIG_HOME.
    let config_home = set("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| set("HOME").map(|home| Path::new(home).join(".config")))
        .ok_or(ConfigError::NoLocation)?;
    Ok(config_home.join("agent-wrapper").join("config.yaml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Config, String> {
        text.parse().map_err(|err| match err {
            ConfigError::Invalid(reason) => reason,
            other => panic!("expected an invalid config, got {other:?}"),
        })
    }

    fn profile<'c>(config: &'c Config, name: &str) -> &'c Profile {
        config
            .profiles
            .get(name)
            .unwrap_or_else(|| panic!("profile '{name}' should exist"))
    }

    #[test]
    fn empty_config_is_valid() {
        let config = parse("").expect("empty file parses");
        assert!(config.profiles.is_empty());
        assert!(
            parse("\n  \n# just a comment\n")
                .unwrap()
                .profiles
                .is_empty()
        );
    }

    #[test]
    fn minimal_profile_gets_defaults() {
        let config = parse("profiles:\n  a:\n    command: claude\n").unwrap();
        let a = profile(&config, "a");
        assert_eq!(a.command, "claude");
        assert_eq!(a.args, Vec::<String>::new());
        assert!(a.env.is_empty());
        assert!(!a.clean);
        assert_eq!(a.agent_type, None);
    }

    #[test]
    fn all_optional_fields_parse() {
        let text = "profiles:\n  b:\n    command: codex\n  a:\n    command: claude\n    \
                    args: [\"-x\"]\n    env:\n      K: v\n    clean: true\n    \
                    agent_type: claude\n    extends: b\n";
        let config = parse(text).unwrap();
        let a = profile(&config, "a");
        assert_eq!(a.args, vec!["-x".to_string()]);
        assert_eq!(a.env.get("K"), Some(&"v".to_string()));
        assert!(a.clean);
        assert_eq!(a.agent_type.as_deref(), Some("claude"));
        assert_eq!(a.extends.as_deref(), Some("b"));
    }

    #[test]
    fn missing_command_is_an_error() {
        let err = parse("profiles:\n  a:\n    args: [\"-x\"]\n").unwrap_err();
        assert_eq!(
            err,
            "profile 'a' is missing a command and does not extend a profile"
        );
    }

    #[test]
    fn blank_command_is_an_error() {
        for text in [
            "profiles:\n  a:\n    command:\n",
            "profiles:\n  a:\n    command: \"\"\n",
            "profiles:\n  a:\n    command: \"   \"\n",
        ] {
            let err = parse(text).unwrap_err();
            assert_eq!(err, "profile 'a' has a blank command", "{text}");
        }
    }

    #[test]
    fn blank_command_on_a_child_does_not_fall_through_to_the_parent() {
        let text = "profiles:\n  base:\n    command: acme-agent\n  \
                    a:\n    extends: base\n    command: \"\"\n";
        let err = parse(text).unwrap_err();
        assert_eq!(err, "profile 'a' has a blank command");
    }

    #[test]
    fn command_with_a_line_break_is_an_error() {
        for text in [
            "profiles:\n  a:\n    command: \"one\\ntwo\"\n",
            "profiles:\n  a:\n    command: \"one\\rtwo\"\n",
        ] {
            let err = parse(text).unwrap_err();
            assert_eq!(
                err, "profile 'a' has a command containing a line break",
                "{text}"
            );
        }
    }

    const WORKED_EXAMPLE: &str = r#"
profiles:
  base:
    command: acme-agent
    args: ["--mode", "fast", "--yes"]
    env:
      ACME_ENDPOINT: http://localhost:9000
      ACME_MODEL: small
    agent_type: acme

  careful:
    extends: base
    args: ["--mode", "careful"]
    env:
      ACME_MODEL: large
"#;

    #[test]
    fn child_with_only_extends_is_an_alias_of_its_parent() {
        let text = r#"
profiles:
  base:
    command: acme-agent
    args: ["--mode", "fast"]
    env:
      ACME_ENDPOINT: http://localhost:9000
    clean: true
    agent_type: acme
  alias:
    extends: base
"#;
        let config = parse(text).unwrap();
        let alias = profile(&config, "alias");
        assert_eq!(
            (
                alias.command.as_str(),
                alias.args.clone(),
                alias.env.clone(),
                alias.clean,
                alias.agent_type.as_deref(),
            ),
            (
                "acme-agent",
                vec!["--mode".to_string(), "fast".to_string()],
                BTreeMap::from([(
                    "ACME_ENDPOINT".to_string(),
                    "http://localhost:9000".to_string()
                )]),
                true,
                Some("acme"),
            )
        );
    }

    #[test]
    fn child_env_overwrites_only_the_matching_parent_keys() {
        let config = parse(WORKED_EXAMPLE).unwrap();
        let careful = profile(&config, "careful");
        assert_eq!(
            careful.env,
            BTreeMap::from([
                (
                    "ACME_ENDPOINT".to_string(),
                    "http://localhost:9000".to_string()
                ),
                ("ACME_MODEL".to_string(), "large".to_string()),
            ])
        );
    }

    #[test]
    fn child_args_replace_the_parent_list() {
        let config = parse(WORKED_EXAMPLE).unwrap();
        let careful = profile(&config, "careful");
        assert_eq!(
            careful.args,
            vec!["--mode".to_string(), "careful".to_string()]
        );
    }

    #[test]
    fn append_args_follow_parent_args_without_changing_the_parent() {
        let config = parse(
            r#"
profiles:
  base:
    command: acme-agent
    args: ["-c", "provider=acme"]
  child:
    extends: base
    append_args: ["-c", "model=big"]
  alias:
    extends: base
"#,
        )
        .unwrap();
        assert_eq!(
            profile(&config, "child").args,
            ["-c", "provider=acme", "-c", "model=big"]
        );
        assert_eq!(profile(&config, "base").args, ["-c", "provider=acme"]);
        assert_eq!(profile(&config, "alias").args, ["-c", "provider=acme"]);
    }

    #[test]
    fn args_and_append_args_on_the_same_profile_are_an_error() {
        let err = parse(
            r"
profiles:
  base:
    command: acme-agent
  child:
    extends: base
    args: []
    append_args: []
",
        )
        .unwrap_err();
        assert_eq!(err, "profile 'child' declares both args and append_args");
    }

    #[test]
    fn append_args_without_extends_is_an_error() {
        for command in ["    command: acme-agent\n", ""] {
            let err = parse(&format!(
                "profiles:\n  child:\n{command}    append_args: []\n"
            ))
            .unwrap_err();
            assert_eq!(
                err,
                "profile 'child' declares append_args but does not extend a profile"
            );
        }
    }

    #[test]
    fn append_args_handles_empty_and_absent_parent_lists() {
        for (parent_args, appended, expected) in [
            ("", "[tail]", vec!["tail"]),
            ("    args: []\n", "[tail]", vec!["tail"]),
            ("    args: [head]\n", "[]", vec!["head"]),
        ] {
            let config = parse(&format!("profiles:\n  base:\n    command: acme-agent\n{parent_args}  child:\n    extends: base\n    append_args: {appended}\n")).unwrap();
            assert_eq!(profile(&config, "child").args, expected);
        }
    }

    #[test]
    fn append_args_requires_a_list() {
        for value in ["scalar", "{key: value}"] {
            let err = parse(&format!("profiles:\n  base:\n    command: acme-agent\n  child:\n    extends: base\n    append_args: {value}\n")).unwrap_err();
            assert!(err.contains("expected a sequence"), "{err}");
        }
    }

    #[test]
    fn an_empty_child_args_list_replaces_the_parent_list() {
        let text = r#"
profiles:
  base:
    command: acme-agent
    args: ["--mode", "fast"]
  quiet:
    extends: base
    args: []
"#;
        let config = parse(text).unwrap();
        assert_eq!(profile(&config, "quiet").args, Vec::<String>::new());
    }

    #[test]
    fn child_scalars_win_over_the_parent() {
        let text = r"
profiles:
  base:
    command: acme-agent
    clean: true
    agent_type: acme
  child:
    extends: base
    command: acme-agent-nightly
    clean: false
    agent_type: acme-nightly
";
        let config = parse(text).unwrap();
        let child = profile(&config, "child");
        assert_eq!(
            (
                child.command.as_str(),
                child.clean,
                child.agent_type.as_deref()
            ),
            ("acme-agent-nightly", false, Some("acme-nightly"))
        );
    }

    #[test]
    fn parentless_profile_has_no_parent_metadata() {
        let config = parse("profiles:\n  a:\n    command: claude\n").unwrap();
        assert_eq!(profile(&config, "a").extends, None);
    }

    #[test]
    fn extending_an_unknown_profile_is_an_error() {
        let err = parse("profiles:\n  careful:\n    extends: missing\n").unwrap_err();
        assert_eq!(err, "profile 'careful' extends unknown profile 'missing'");
    }

    #[test]
    fn extending_itself_is_an_error() {
        let err = parse("profiles:\n  careful:\n    extends: careful\n").unwrap_err();
        assert_eq!(err, "profile 'careful' extends itself");
    }

    #[test]
    fn extending_a_profile_that_extends_another_is_an_error() {
        let text = "profiles:\n  root:\n    command: x\n  base:\n    extends: root\n  \
                    careful:\n    extends: base\n";
        let err = parse(text).unwrap_err();
        assert_eq!(
            err,
            "profile 'careful' extends 'base', which itself extends 'root'. \
             One level only, a parent may not have extends."
        );
    }

    #[test]
    fn a_duplicate_name_is_reported_before_inheritance() {
        let text = "profiles:\n  a:\n    extends: missing\n  a:\n    command: x\n";
        let err = parse(text).unwrap_err();
        assert!(
            err.contains("duplicate"),
            "the raw check should win, got: {err}"
        );
    }

    #[test]
    fn an_invalid_name_is_reported_before_inheritance() {
        let text = "profiles:\n  a:\n    extends: missing\n  \"bad name\":\n    command: x\n";
        let err = parse(text).unwrap_err();
        assert!(
            err.contains("bad name") && !err.contains("extends"),
            "the raw check should win, got: {err}"
        );
    }

    #[test]
    fn a_command_less_parent_is_reported_under_its_own_name() {
        let text = "profiles:\n  child:\n    extends: zbase\n  zbase:\n    args: [\"-x\"]\n";
        let err = parse(text).unwrap_err();
        assert_eq!(
            err,
            "profile 'zbase' is missing a command and does not extend a profile"
        );
    }

    #[test]
    fn a_child_declaring_clean_is_clean_under_a_parent_without_it() {
        let text = "profiles:\n  base:\n    command: acme-agent\n  \
                    sealed:\n    extends: base\n    clean: true\n";
        let config = parse(text).unwrap();
        assert!(profile(&config, "sealed").clean);
    }

    #[test]
    fn a_field_written_with_no_value_keeps_its_type_error() {
        let err = parse("profiles:\n  a:\n    command: x\n    clean:\n").unwrap_err();
        assert!(
            err.contains("expected a boolean"),
            "a null value is not an absent field, got: {err}"
        );
    }

    #[test]
    fn a_malformed_extends_value_is_rejected() {
        let err = parse("profiles:\n  a:\n    extends: [base]\n").unwrap_err();
        assert!(err.contains("extends"), "should name the field, got: {err}");
    }

    #[test]
    fn unknown_top_level_key_is_rejected() {
        let err = parse("porfiles:\n  a:\n    command: x\n").unwrap_err();
        assert!(
            err.contains("porfiles") || err.contains("unknown"),
            "should flag the unknown key, got: {err}"
        );
    }

    #[test]
    fn unknown_profile_key_is_rejected() {
        let err = parse("profiles:\n  a:\n    command: x\n    arg: [\"-x\"]\n").unwrap_err();
        assert!(
            err.contains("arg") || err.contains("unknown"),
            "should flag the unknown key, got: {err}"
        );
    }

    #[test]
    fn duplicate_profile_names_are_rejected() {
        let err = parse("profiles:\n  a:\n    command: x\n  a:\n    command: y\n").unwrap_err();
        assert!(
            err.contains("duplicate") && err.contains('a'),
            "should flag the duplicate name, got: {err}"
        );
    }

    #[test]
    fn scalar_env_values_are_coerced_to_text() {
        let text = "profiles:\n  a:\n    command: x\n    \
                    env:\n      PORT: 8080\n      FLAG: true\n";
        let config = parse(text).unwrap();
        let a = profile(&config, "a");
        assert_eq!(a.env.get("PORT"), Some(&"8080".to_string()));
        assert_eq!(a.env.get("FLAG"), Some(&"true".to_string()));
    }

    #[test]
    fn the_last_value_of_a_repeated_variable_wins() {
        let text = "profiles:\n  a:\n    command: x\n    \
                    env:\n      K: first\n      K: last\n";
        let config = parse(text).unwrap();
        assert_eq!(
            profile(&config, "a").env,
            BTreeMap::from([("K".to_string(), "last".to_string())])
        );
    }

    #[test]
    fn an_env_without_a_value_is_empty() {
        let config = parse("profiles:\n  a:\n    command: x\n    env:\n").unwrap();
        assert_eq!(profile(&config, "a").env, BTreeMap::new());
    }

    #[test]
    fn an_env_that_is_not_a_map_is_reported_without_its_value() {
        for value in [
            "API_KEY=hunter2",
            "'hunter2'",
            "40028922",
            "-40028922",
            "340282366920938463463374607431768211400",
            "-170141183460469231731687303715884105000",
            "40.028922",
        ] {
            let err = parse(&format!(
                "profiles:\n  a:\n    command: x\n    env: {value}\n"
            ))
            .unwrap_err();
            assert!(
                err.contains("profiles.a.env") && err.contains("line 4 column 10"),
                "should give the place of {value}, got: {err}"
            );
            for part in ["hunter2", "028922", "0282366", "7014118"] {
                assert!(!err.contains(part), "should not quote {value}, got: {err}");
            }
        }
    }

    #[test]
    fn a_variable_name_with_an_equals_sign_is_reported_without_its_text() {
        for (env, place) in [
            (" {API_KEY=hunter2}", "line 4 column 11"),
            ("\n      OK: v\n      API_KEY=hunter2: v", "line 6 column 7"),
        ] {
            let err =
                parse(&format!("profiles:\n  a:\n    command: x\n    env:{env}\n")).unwrap_err();
            assert!(
                err.contains("profiles.a.env") && err.contains(place),
                "should give the place in {env}, got: {err}"
            );
            assert!(!err.contains("hunter2"), "should not quote it, got: {err}");
        }
    }

    #[test]
    fn list_env_value_is_an_error() {
        let err =
            parse("profiles:\n  a:\n    command: x\n    env:\n      L: [1, 2]\n").unwrap_err();
        assert!(err.contains('L'), "should name the env key, got: {err}");
    }

    #[test]
    fn map_env_value_is_an_error() {
        let err = parse("profiles:\n  a:\n    command: x\n    env:\n      M:\n        nested: 1\n")
            .unwrap_err();
        assert!(err.contains('M'), "should name the env key, got: {err}");
    }

    #[test]
    fn explicitly_typed_malformed_env_is_reported_without_its_value() {
        for value in [
            "!!int demo-secret",
            "!!bool demo-secret",
            "!!float demo-secret",
            "!!null demo-secret",
            "!custom demo-secret",
        ] {
            let err = parse(&format!(
                "profiles:\n  a:\n    command: x\n    env: {value}\n"
            ))
            .unwrap_err();
            assert!(
                err.contains("profiles.a.env") && err.contains("line 4 column 10"),
                "should give the place of {value}, got: {err}"
            );
            assert!(
                !err.contains("demo-secret"),
                "should not quote {value}, got: {err}"
            );
        }
    }

    #[test]
    fn nested_malformed_env_value_names_key_without_leaking_value() {
        for (value, place) in [
            ("[demo-secret]", "line 5 column 16"),
            ("!tag [demo-secret]", "line 5 column 16"),
            ("\n        nested: demo-secret", "line 6 column 9"),
        ] {
            let err = parse(&format!(
                "profiles:\n  a:\n    command: x\n    env:\n      API_KEY: {value}\n"
            ))
            .unwrap_err();
            assert!(
                err.contains("profiles.a.env.API_KEY") && err.contains(place),
                "should name key and place for {value}, got: {err}"
            );
            assert!(
                !err.contains("demo-secret") && !err.contains("nested"),
                "should not leak value for {value}, got: {err}"
            );
        }
    }

    #[test]
    fn malformed_env_keys_do_not_leak_values() {
        for (env, place) in [
            ("\n      API_KEY=demo-secret: [1, 2]", "line 5 column 7"),
            (" { [demo-secret]: v }", "line 4 column 12"),
            (" { {a: demo-secret}: v }", "line 4 column 12"),
        ] {
            let err =
                parse(&format!("profiles:\n  a:\n    command: x\n    env:{env}\n")).unwrap_err();
            assert!(
                err.contains("profiles.a.env") && err.contains(place),
                "should give the place in {env}, got: {err}"
            );
            assert!(
                !err.contains("demo-secret"),
                "should not leak key in {env}, got: {err}"
            );
        }
    }

    #[test]
    fn explicit_null_env_is_rejected_and_tagged_map_is_accepted() {
        let err = parse("profiles:\n  a:\n    command: x\n    env: null\n").unwrap_err();
        assert!(
            err.contains("profiles.a.env") && err.contains("line 4 column 10"),
            "explicit null env should fail at line 4 column 10, got: {err}"
        );

        let config = parse("profiles:\n  a:\n    command: x\n    env: !x {A: B}\n").unwrap();
        assert_eq!(
            profile(&config, "a").env,
            BTreeMap::from([("A".to_string(), "B".to_string())])
        );
    }

    #[test]
    fn profile_name_charset_is_enforced() {
        for bad in ["bad name", "bad!", "wow$"] {
            let text = format!("profiles:\n  \"{bad}\":\n    command: x\n");
            let err = parse(&text).unwrap_err();
            assert!(
                err.contains(bad),
                "name '{bad}' should be rejected, got: {err}"
            );
        }
    }

    #[test]
    fn profile_name_error_states_the_full_pattern() {
        let err = parse("profiles:\n  \"bad!\":\n    command: x\n").unwrap_err();
        assert!(
            err.contains("[A-Za-z0-9_-]+"),
            "message should state the pattern with its quantifier, got: {err}"
        );
    }

    #[test]
    fn profile_name_must_not_start_with_dash() {
        let err = parse("profiles:\n  \"-x\":\n    command: x\n").unwrap_err();
        assert!(err.contains("-x"), "should reject leading dash, got: {err}");
    }

    #[test]
    fn valid_profile_names_are_accepted() {
        let text = "profiles:\n  claude-yolo_2:\n    command: x\n  A9:\n    command: y\n";
        let config = parse(text).expect("valid names parse");
        assert!(config.profiles.contains_key("claude-yolo_2"));
        assert!(config.profiles.contains_key("A9"));
    }
}
