use std::borrow::Cow;
use std::collections::BTreeMap;

use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Text a setting shows: a literal in a compiled plugin, or owned when read from a manifest.
pub type Text = Cow<'static, str>;

/// One thing an administrator can set on a plugin, shown as a field on its settings form.
///
/// It serializes to, and reads from, JSON such as
/// `{"key": "message", "label": "Message", "kind": "textarea", "required": true, "max": 280}`,
/// so a plugin loaded at runtime can describe its settings in its manifest. Only `key`, `label`
/// and `kind` are needed; a select also needs `options`, each with a `value` and a `label`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "SettingSpec")]
pub struct Setting {
    key: Text,
    label: Text,
    help: Option<Text>,
    #[serde(flatten)]
    kind: SettingKind,
    default: Value,
    required: bool,
    /// The most characters a text may hold.
    max: Option<usize>,
}

/// How a setting is entered.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SettingKind {
    Text,
    Textarea,
    Url,
    Toggle,
    Select {
        options: Vec<Choice>,
    },
    /// A moment, kept as an RFC 3339 timestamp in UTC such as `2026-12-24T18:00:00Z`.
    Datetime,
}

/// One option of a [`SettingKind::Select`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Choice {
    pub value: Text,
    pub label: Text,
}

/// A setting as written in JSON, where everything but the key, label and kind may be left out.
#[derive(Deserialize)]
struct SettingSpec {
    key: String,
    label: String,
    #[serde(default)]
    help: Option<String>,
    #[serde(flatten)]
    kind: SettingKind,
    #[serde(default)]
    default: Value,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    max: Option<usize>,
}

impl From<SettingSpec> for Setting {
    fn from(spec: SettingSpec) -> Self {
        let mut setting = Self::new(spec.key, spec.label, spec.kind);
        // A default that doesn't fit the setting, such as an option that isn't listed, is ignored.
        setting.default = setting.restore(Some(&spec.default));
        setting.help = spec.help.map(Cow::Owned);
        setting.required = spec.required;
        setting.max = spec.max;
        setting
    }
}

impl Setting {
    fn new(key: impl Into<Text>, label: impl Into<Text>, kind: SettingKind) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            help: None,
            default: kind.blank(),
            kind,
            required: false,
            max: None,
        }
    }

    /// A line of text.
    pub fn text(key: impl Into<Text>, label: impl Into<Text>) -> Self {
        Self::new(key, label, SettingKind::Text)
    }

    /// Text that may run over several lines.
    pub fn textarea(key: impl Into<Text>, label: impl Into<Text>) -> Self {
        Self::new(key, label, SettingKind::Textarea)
    }

    /// A web address starting with `https://` or `http://`.
    pub fn url(key: impl Into<Text>, label: impl Into<Text>) -> Self {
        Self::new(key, label, SettingKind::Url)
    }

    /// A date and time of day. Forms should send it with its offset, such as
    /// `2026-12-24T19:00:00+07:00`; it is kept in UTC and read with [`Settings::time`].
    pub fn datetime(key: impl Into<Text>, label: impl Into<Text>) -> Self {
        Self::new(key, label, SettingKind::Datetime)
    }

    /// An on or off switch, off unless given a [`default`](Self::default).
    pub fn toggle(key: impl Into<Text>, label: impl Into<Text>) -> Self {
        Self::new(key, label, SettingKind::Toggle)
    }

    /// One of `options`, given as `(value, label)` pairs; the first is the default.
    pub fn select(key: impl Into<Text>, label: impl Into<Text>, options: &[(&'static str, &'static str)]) -> Self {
        let options = options
            .iter()
            .map(|&(value, label)| Choice {
                value: value.into(),
                label: label.into(),
            })
            .collect();
        Self::new(key, label, SettingKind::Select { options })
    }

    /// A hint under the field.
    pub fn help(mut self, help: impl Into<Text>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// The value before an administrator changes it.
    pub fn default(mut self, value: impl Into<Value>) -> Self {
        self.default = value.into();
        self
    }

    /// Refuses an empty value.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Refuses text longer than `max` characters.
    pub fn max_length(mut self, max: usize) -> Self {
        self.max = Some(max);
        self
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn kind(&self) -> &SettingKind {
        &self.kind
    }

    /// Reads a submitted value, or says what's wrong with it.
    fn accept(&self, value: Option<&Value>) -> Result<Value, &'static str> {
        if let SettingKind::Toggle = self.kind {
            return Ok(Value::from(match value {
                Some(Value::Bool(on)) => *on,
                Some(Value::String(text)) => matches!(text.as_str(), "true" | "1" | "on"),
                Some(Value::Number(number)) => number.as_i64() == Some(1),
                _ => false,
            }));
        }

        let text = match value {
            Some(Value::String(text)) => text.trim().to_owned(),
            Some(Value::Number(number)) => number.to_string(),
            _ => String::new(),
        };
        if text.is_empty() {
            return if self.required {
                Err("Fill this in.")
            } else {
                Ok(Value::from(""))
            };
        }
        if self.max.is_some_and(|max| text.chars().count() > max) {
            return Err("This is too long.");
        }

        match &self.kind {
            SettingKind::Url if !is_web_address(&text) => Err("Enter an address that starts with https://."),
            SettingKind::Datetime => text
                .parse::<Timestamp>()
                .map(|moment| Value::from(moment.to_string()))
                .map_err(|_| "Enter a date and time."),
            SettingKind::Select { options } if !options.iter().any(|choice| choice.value == text.as_str()) => {
                Err("Pick one of the options.")
            }
            _ => Ok(Value::from(text)),
        }
    }

    /// A stored value that still fits the setting, or its default.
    fn restore(&self, value: Option<&Value>) -> Value {
        let fits = match (&self.kind, value) {
            (SettingKind::Toggle, Some(Value::Bool(_))) => true,
            (SettingKind::Select { options }, Some(Value::String(text))) => {
                options.iter().any(|choice| choice.value == text.as_str())
            }
            (SettingKind::Datetime, Some(Value::String(text))) => text.is_empty() || text.parse::<Timestamp>().is_ok(),
            (SettingKind::Toggle | SettingKind::Select { .. } | SettingKind::Datetime, _) => false,
            (_, Some(Value::String(_))) => true,
            _ => false,
        };

        match value {
            Some(value) if fits => value.clone(),
            _ => self.default.clone(),
        }
    }
}

impl SettingKind {
    /// The value of a setting of this kind before anything is chosen.
    fn blank(&self) -> Value {
        match self {
            Self::Toggle => Value::from(false),
            Self::Select { options } => options
                .first()
                .map_or(Value::from(""), |choice| Value::from(choice.value.as_ref())),
            _ => Value::from(""),
        }
    }
}

fn is_web_address(text: &str) -> bool {
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://"));
    rest.is_some_and(|rest| !rest.is_empty() && !rest.chars().any(char::is_whitespace))
}

/// A plugin's settings as it runs with them: what the administrator saved, with defaults for the rest.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Settings(Map<String, Value>);

impl Settings {
    /// The saved values that still fit `schema`, and defaults for the others.
    pub(crate) fn resolve(schema: &[Setting], stored: &Map<String, Value>) -> Self {
        Self(
            schema
                .iter()
                .map(|setting| (setting.key.to_string(), setting.restore(stored.get(setting.key()))))
                .collect(),
        )
    }

    /// Checks submitted values against `schema`, keeping only the settings it names.
    pub(crate) fn validate(
        schema: &[Setting],
        input: &Map<String, Value>,
    ) -> Result<Self, BTreeMap<String, &'static str>> {
        let mut values = Map::new();
        let mut errors = BTreeMap::new();
        for setting in schema {
            match setting.accept(input.get(setting.key())) {
                Ok(value) => {
                    values.insert(setting.key.to_string(), value);
                }
                Err(message) => {
                    errors.insert(setting.key.to_string(), message);
                }
            }
        }

        if errors.is_empty() {
            Ok(Self(values))
        } else {
            Err(errors)
        }
    }

    pub(crate) fn into_map(self) -> Map<String, Value> {
        self.0
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    /// A text setting, or an empty string.
    pub fn text(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or_default()
    }

    /// A datetime setting, or `None` when it is empty.
    pub fn time(&self, key: &str) -> Option<Timestamp> {
        self.text(key).parse().ok()
    }

    /// A toggle, off when missing.
    pub fn flag(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or_default()
    }

    pub fn as_map(&self) -> &Map<String, Value> {
        &self.0
    }
}
